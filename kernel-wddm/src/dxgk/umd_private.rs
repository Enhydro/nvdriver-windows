//! UMD-private submission-envelope validation glue (P-GLM-13).
//!
//! Thin kernel-side adapter over the pure validators:
//! `nv_win_abi::umd_submit` wire layouts and
//! `nv_win_core::gpu::umd_submit_valid::SubmitValidator`. Handlers
//! pass real private-data pointers/lengths from the current DDI
//! call; this module copies bounded prefixes into stack buffers
//! (never dereferencing beyond the caller-provided length) and
//! runs the pure validator. Magic-gated: payloads that do not
//! start with an envelope magic are `NotEnvelope` and the caller
//! keeps its existing behavior; envelope-shaped payloads that
//! fail validation are `Invalid` and the caller fails closed.
//! No execution, no ring pushes, no state change on error.

use nv_win_abi::umd_submit::{
    UmdAllocHandle, UmdAllocPrivate, UmdDevicePrivate, UmdPatchEntry, UmdSubmitDesc,
    MAX_SUBMIT_ALLOCS, MAX_SUBMIT_PATCHES, UMD_ALLOC_PRIVATE_MAGIC, UMD_DEVICE_PRIVATE_MAGIC,
    UMD_SUBMIT_DESC_MAGIC,
};
use nv_win_abi::Wire;
use nv_win_core::gpu::umd_submit_valid::{
    validate_alloc_bytes, validate_device_bytes, validate_submit_bytes, SubmitAbiError,
    SubmitValidator,
};

/// Bounded copy used for every envelope read below.
const MAX_ENVELOPE_COPY: usize = UmdSubmitDesc::SIZE
    + MAX_SUBMIT_ALLOCS * UmdAllocHandle::SIZE
    + MAX_SUBMIT_PATCHES * UmdPatchEntry::SIZE;

/// The validator lives by value in `WddmAdapterContext` and is built
/// by value in `DxgkDdiAddDevice`; it must stay well under the
/// 1 KiB kernel stack-frame limit (304 B by layout: 64 x u32 handles
/// plus the caps blob and scalars).
const _: () = assert!(core::mem::size_of::<SubmitValidator>() <= 1024);

/// Outcome of one envelope inspection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvelopeVerdict {
    /// Payload does not start with a submission-envelope magic.
    NotEnvelope,
    Valid(EnvelopeOk),
    Invalid(u64),
}

/// Successful validation summary for change-only logging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EnvelopeOk {
    /// 1 = device (NVDU), 2 = allocation (NVSA), 3 = submission (NVSB).
    pub kind: u64,
    /// Device: node ordinal. Allocation: 0. Submission: alloc count.
    pub x: u32,
    /// Submission: patch count. Other kinds: 0.
    pub y: u32,
}

fn err_code(err: SubmitAbiError) -> u64 {
    match err {
        SubmitAbiError::BadLength => 1,
        SubmitAbiError::BadMagic => 2,
        SubmitAbiError::BadVersion => 3,
        SubmitAbiError::BadChecksum => 4,
        SubmitAbiError::BadEngine => 5,
        SubmitAbiError::BadNode => 6,
        SubmitAbiError::BadDims => 7,
        SubmitAbiError::BadMips => 8,
        SubmitAbiError::BadFormat => 9,
        SubmitAbiError::BadBindFlags => 10,
        SubmitAbiError::BadTiling => 11,
        SubmitAbiError::ZeroSize => 12,
        SubmitAbiError::BadCapsSize => 13,
        SubmitAbiError::CapsTooSmall => 14,
        SubmitAbiError::CapsTooLarge => 15,
        SubmitAbiError::ZeroCmdLength => 16,
        SubmitAbiError::CmdTooLarge => 17,
        SubmitAbiError::CmdNotDwordMultiple => 18,
        SubmitAbiError::CmdVaUnaligned => 19,
        SubmitAbiError::CmdVaZero => 20,
        SubmitAbiError::FenceNotMonotonic => 21,
        SubmitAbiError::TooManyAllocs => 22,
        SubmitAbiError::TooManyPatches => 23,
        SubmitAbiError::CountMismatch => 24,
        SubmitAbiError::UnknownAllocHandle => 25,
        SubmitAbiError::ZeroHandle => 26,
        SubmitAbiError::BadHandleFlags => 27,
        SubmitAbiError::PatchOutOfRange => 28,
        SubmitAbiError::PatchUnaligned => 29,
        SubmitAbiError::PatchSlotOutOfRange => 30,
        SubmitAbiError::ReservedNonZero => 31,
        SubmitAbiError::BadPresentFlag => 32,
        SubmitAbiError::RenderTargetNeedsColorBind => 33,
        SubmitAbiError::DepthStencilNeedsDepthBind => 34,
    }
}

/// Copy up to `out.len()` bytes from a caller-provided private-data
/// pointer bounded by `len`. Returns false when the pointer/length
/// cannot satisfy even a 4-byte magic read.
fn copy_prefix(ptr: usize, len: u32, out: &mut [u8]) -> bool {
    if ptr == 0 || len < 4 || out.is_empty() {
        return false;
    }
    let n = (len as usize).min(out.len());
    let Some(dst) = out.get_mut(..n) else {
        return false;
    };
    // `ptr`/`len` come from the current DDI call's private-data fields
    // (dxgkrnl-supplied buffers for Escape/SubmitCommand and
    // UMD-supplied buffers already dereferenced by the existing
    // handlers at these call sites). The copy is bounded by both the
    // caller-provided `len` and the fixed stack destination length,
    // and reads no byte past the provided private-data extent.
    // SAFETY: bounded by caller-provided `len` and destination length above.
    unsafe {
        core::ptr::copy_nonoverlapping(ptr as *const u8, dst.as_mut_ptr(), n);
    }
    true
}

fn magic_of(prefix: &[u8]) -> Option<u32> {
    let head = prefix.get(..4)?;
    let bytes: [u8; 4] = head.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

/// Read only the first 4 bytes at `ptr` (bounded by `len`). Inspectors
/// call this before any wider copy so non-envelope payloads (the
/// overwhelmingly common stock/WARP/NVDX traffic) are classified
/// `NotEnvelope` after a 4-byte bounded read.
fn read_magic(ptr: usize, len: u32) -> Option<u32> {
    let mut head = [0u8; 4];
    if !copy_prefix(ptr, len, &mut head) {
        return None;
    }
    magic_of(&head)
}

/// Validate an NVDU device envelope at `ptr` (bounded copy).
pub fn inspect_device_private(state: &SubmitValidator, ptr: usize, len: u32) -> EnvelopeVerdict {
    if read_magic(ptr, len) != Some(UMD_DEVICE_PRIVATE_MAGIC) {
        return EnvelopeVerdict::NotEnvelope;
    }
    let mut buf = [0u8; UmdDevicePrivate::SIZE];
    if !copy_prefix(ptr, len, &mut buf) {
        return EnvelopeVerdict::NotEnvelope;
    }
    match validate_device_bytes(state, &buf) {
        Ok(()) => match UmdDevicePrivate::decode(&buf) {
            Ok(dev) => EnvelopeVerdict::Valid(EnvelopeOk {
                kind: 1,
                x: dev.node_ordinal,
                y: 0,
            }),
            Err(_) => EnvelopeVerdict::Invalid(err_code(SubmitAbiError::BadLength)),
        },
        Err(err) => EnvelopeVerdict::Invalid(err_code(err)),
    }
}

/// Validate an NVSA allocation envelope at `ptr` (bounded copy).
/// Size of dxgkrnl standard-allocation private data
/// (`STD_ALLOC_PRIV_SIZE` in dxgk.rs). Its first dword is the ASCII
/// magic "NVSA" — byte-identical to `UMD_ALLOC_PRIVATE_MAGIC` —
/// so size is the only discriminator: std blobs (0x20 B) are never
/// envelopes and must fall through to the existing std handling.
const STD_ALLOC_PRIV_SIZE: u32 = 0x20;

pub fn inspect_alloc_private(state: &SubmitValidator, ptr: usize, len: u32) -> EnvelopeVerdict {
    if read_magic(ptr, len) != Some(UMD_ALLOC_PRIVATE_MAGIC) {
        return EnvelopeVerdict::NotEnvelope;
    }
    if len == STD_ALLOC_PRIV_SIZE {
        // dxgkrnl standard allocation (primary/shadow/staging/GDI):
        // same magic, different contract — not an envelope.
        return EnvelopeVerdict::NotEnvelope;
    }
    let mut buf = [0u8; UmdAllocPrivate::SIZE];
    if !copy_prefix(ptr, len, &mut buf) {
        return EnvelopeVerdict::NotEnvelope;
    }
    match validate_alloc_bytes(state, &buf) {
        Ok(()) => EnvelopeVerdict::Valid(EnvelopeOk {
            kind: 2,
            x: 0,
            y: 0,
        }),
        Err(err) => EnvelopeVerdict::Invalid(err_code(err)),
    }
}

/// Validate an NVSB submission envelope at `ptr` (bounded copy of
/// header + handle/patch lists, capped at the validator maxima).
pub fn inspect_submit_private(
    state: &mut SubmitValidator,
    ptr: usize,
    len: u32,
) -> EnvelopeVerdict {
    if read_magic(ptr, len) != Some(UMD_SUBMIT_DESC_MAGIC) {
        return EnvelopeVerdict::NotEnvelope;
    }
    let mut header = [0u8; UmdSubmitDesc::SIZE];
    if !copy_prefix(ptr, len, &mut header) {
        return EnvelopeVerdict::NotEnvelope;
    }
    let desc = match UmdSubmitDesc::decode(&header) {
        Ok(desc) => desc,
        Err(_) => return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::BadLength)),
    };
    let allocs_len = match (desc.alloc_count as usize).checked_mul(UmdAllocHandle::SIZE) {
        Some(n) => n,
        None => return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::CountMismatch)),
    };
    let patches_len = match (desc.patch_count as usize).checked_mul(UmdPatchEntry::SIZE) {
        Some(n) => n,
        None => return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::CountMismatch)),
    };
    let total = match UmdSubmitDesc::SIZE
        .checked_add(allocs_len)
        .and_then(|n| n.checked_add(patches_len))
    {
        Some(n) => n,
        None => return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::CountMismatch)),
    };
    if total > len as usize || total > MAX_ENVELOPE_COPY {
        return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::CountMismatch));
    }
    let mut buf = [0u8; MAX_ENVELOPE_COPY];
    let dest = match buf.get_mut(..total) {
        Some(slice) => slice,
        None => return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::BadLength)),
    };
    if !copy_prefix(ptr, len, dest) {
        return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::BadLength));
    }
    let (header_slice, rest) = match buf.split_at_checked(UmdSubmitDesc::SIZE) {
        Some(pair) => pair,
        None => return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::BadLength)),
    };
    let (allocs_slice, patches_slice) = match rest.split_at_checked(allocs_len) {
        Some(pair) => pair,
        None => return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::CountMismatch)),
    };
    let patches_slice = match patches_slice.get(..patches_len) {
        Some(slice) => slice,
        None => return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::CountMismatch)),
    };
    match validate_submit_bytes(state, header_slice, allocs_slice, patches_slice) {
        Ok(()) => EnvelopeVerdict::Valid(EnvelopeOk {
            kind: 3,
            x: desc.alloc_count,
            y: desc.patch_count,
        }),
        Err(err) => EnvelopeVerdict::Invalid(err_code(err)),
    }
}

/// Validate any submission envelope found at the start of an Escape
/// payload buffer (already a kernel slice; no copying needed).
pub fn validate_escape_envelope(state: &mut SubmitValidator, buf: &[u8]) -> EnvelopeVerdict {
    let Some(magic) = magic_of(buf) else {
        return EnvelopeVerdict::NotEnvelope;
    };
    if magic == UMD_DEVICE_PRIVATE_MAGIC {
        let slice = buf.get(..UmdDevicePrivate::SIZE).unwrap_or(&[]);
        return match validate_device_bytes(state, slice) {
            Ok(()) => match UmdDevicePrivate::decode(slice) {
                Ok(dev) => EnvelopeVerdict::Valid(EnvelopeOk {
                    kind: 1,
                    x: dev.node_ordinal,
                    y: 0,
                }),
                Err(_) => EnvelopeVerdict::Invalid(err_code(SubmitAbiError::BadLength)),
            },
            Err(err) => EnvelopeVerdict::Invalid(err_code(err)),
        };
    }
    if magic == UMD_ALLOC_PRIVATE_MAGIC {
        let slice = buf.get(..UmdAllocPrivate::SIZE).unwrap_or(&[]);
        return match validate_alloc_bytes(state, slice) {
            Ok(()) => EnvelopeVerdict::Valid(EnvelopeOk {
                kind: 2,
                x: 0,
                y: 0,
            }),
            Err(err) => EnvelopeVerdict::Invalid(err_code(err)),
        };
    }
    if magic != UMD_SUBMIT_DESC_MAGIC {
        return EnvelopeVerdict::NotEnvelope;
    }
    let Some(header) = buf.get(..UmdSubmitDesc::SIZE) else {
        return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::BadLength));
    };
    let desc = match UmdSubmitDesc::decode(header) {
        Ok(desc) => desc,
        Err(_) => return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::BadLength)),
    };
    let allocs_len = match (desc.alloc_count as usize).checked_mul(UmdAllocHandle::SIZE) {
        Some(n) => n,
        None => return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::CountMismatch)),
    };
    let patches_len = match (desc.patch_count as usize).checked_mul(UmdPatchEntry::SIZE) {
        Some(n) => n,
        None => return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::CountMismatch)),
    };
    let total = match UmdSubmitDesc::SIZE
        .checked_add(allocs_len)
        .and_then(|n| n.checked_add(patches_len))
    {
        Some(n) => n,
        None => return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::CountMismatch)),
    };
    if total > buf.len() {
        return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::CountMismatch));
    }
    let Some(allocs_slice) = buf.get(UmdSubmitDesc::SIZE..UmdSubmitDesc::SIZE + allocs_len) else {
        return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::CountMismatch));
    };
    let Some(patches_slice) = buf.get(UmdSubmitDesc::SIZE + allocs_len..total) else {
        return EnvelopeVerdict::Invalid(err_code(SubmitAbiError::CountMismatch));
    };
    match validate_submit_bytes(state, header, allocs_slice, patches_slice) {
        Ok(()) => EnvelopeVerdict::Valid(EnvelopeOk {
            kind: 3,
            x: desc.alloc_count,
            y: desc.patch_count,
        }),
        Err(err) => EnvelopeVerdict::Invalid(err_code(err)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nv_win_abi::umd_submit::{UmdAllocPrivate, UmdDevicePrivate, UmdSubmitDesc};

    /// Deterministic xorshift64* PRNG for reproducible fixtures.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn fill(&mut self, out: &mut [u8]) {
            for chunk in out.chunks_mut(8) {
                let bytes = self.next().to_le_bytes();
                for (dst, src) in chunk.iter_mut().zip(bytes.iter()) {
                    *dst = *src;
                }
            }
        }
    }

    const MAGICS: [u32; 3] = [
        UMD_DEVICE_PRIVATE_MAGIC,
        UMD_ALLOC_PRIVATE_MAGIC,
        UMD_SUBMIT_DESC_MAGIC,
    ];

    fn forbid_magics(buf: &mut [u8]) {
        if buf.len() >= 4 {
            for magic in MAGICS {
                if magic_of(buf) == Some(magic) {
                    buf[0] ^= 0xff;
                }
            }
        }
    }

    #[test]
    fn random_non_magic_buffers_are_not_envelopes() {
        // Property: for every size 0..=512, buffers whose first dword is
        // not an envelope magic must classify NotEnvelope on every entry
        // point — including null/truncated pointers. This is the
        // regression guarantee for stock/WARP/NVDX traffic.
        let state = SubmitValidator::with_reference_caps();
        let mut rng = Rng(0x1234_5678_9abc_def1);
        let sizes = [
            0usize, 1, 2, 3, 4, 5, 8, 16, 23, 24, 31, 32, 33, 43, 44, 45, 48, 49, 64, 128, 256,
            428, 512,
        ];
        for size in sizes {
            let mut buf = [0u8; 512];
            rng.fill(&mut buf);
            forbid_magics(&mut buf);
            let slice = buf.get(..size).unwrap_or(&[]);
            let ptr = slice.as_ptr() as usize;
            let len = size as u32;
            assert_eq!(
                inspect_device_private(&state, ptr, len),
                EnvelopeVerdict::NotEnvelope,
                "device size {size}"
            );
            assert_eq!(
                inspect_alloc_private(&state, ptr, len),
                EnvelopeVerdict::NotEnvelope,
                "alloc size {size}"
            );
            let mut submit_state = SubmitValidator::with_reference_caps();
            assert_eq!(
                inspect_submit_private(&mut submit_state, ptr, len),
                EnvelopeVerdict::NotEnvelope,
                "submit size {size}"
            );
            let mut esc_state = SubmitValidator::with_reference_caps();
            assert_eq!(
                validate_escape_envelope(&mut esc_state, slice),
                EnvelopeVerdict::NotEnvelope,
                "escape size {size}"
            );
        }
        // Null and sub-magic-size pointers are NotEnvelope too.
        assert_eq!(
            inspect_alloc_private(&state, 0, 512),
            EnvelopeVerdict::NotEnvelope
        );
        assert_eq!(
            inspect_submit_private(&mut SubmitValidator::with_reference_caps(), 0, 512),
            EnvelopeVerdict::NotEnvelope
        );
    }

    #[test]
    fn std_alloc_shape_is_not_an_envelope() {
        // Regression (P-GLM-14): dxgkrnl standard-allocation private data
        // starts with the same "NVSA" dword as UMD_ALLOC_PRIVATE_MAGIC
        // but is 0x20 bytes (STD_ALLOC_PRIV_SIZE). It must classify
        // NotEnvelope so std primary/shadow/staging allocations keep
        // flowing through the existing std path.
        let state = SubmitValidator::with_reference_caps();
        let mut buf = [0u8; 512];
        buf[0..4].copy_from_slice(&UMD_ALLOC_PRIVATE_MAGIC.to_le_bytes());
        buf[4..8].copy_from_slice(&1u32.to_le_bytes()); // std kind = SHAREDPRIMARYSURFACE
        assert_eq!(
            inspect_alloc_private(&state, buf.as_ptr() as usize, STD_ALLOC_PRIV_SIZE),
            EnvelopeVerdict::NotEnvelope
        );
        // Same magic at envelope size goes through validation and fails
        // closed on the zeroed remainder (bad checksum/fields).
        assert_ne!(
            inspect_alloc_private(&state, buf.as_ptr() as usize, UmdAllocPrivate::SIZE as u32),
            EnvelopeVerdict::NotEnvelope
        );
    }

    #[test]
    fn magic_present_garbage_fails_closed_not_skipped() {
        // Envelope magics with garbage bodies must be Invalid (fail
        // closed), never silently NotEnvelope.
        let state = SubmitValidator::with_reference_caps();
        let mut dev = [0u8; UmdDevicePrivate::SIZE];
        dev[0..4].copy_from_slice(&UMD_DEVICE_PRIVATE_MAGIC.to_le_bytes());
        assert!(matches!(
            inspect_device_private(&state, dev.as_ptr() as usize, dev.len() as u32),
            EnvelopeVerdict::Invalid(_)
        ));
        let mut sub = [0u8; UmdSubmitDesc::SIZE];
        sub[0..4].copy_from_slice(&UMD_SUBMIT_DESC_MAGIC.to_le_bytes());
        let mut submit_state = SubmitValidator::with_reference_caps();
        assert!(matches!(
            inspect_submit_private(&mut submit_state, sub.as_ptr() as usize, sub.len() as u32),
            EnvelopeVerdict::Invalid(_)
        ));
        let mut esc_state = SubmitValidator::with_reference_caps();
        assert!(matches!(
            validate_escape_envelope(&mut esc_state, &dev),
            EnvelopeVerdict::Invalid(_)
        ));
    }
}
