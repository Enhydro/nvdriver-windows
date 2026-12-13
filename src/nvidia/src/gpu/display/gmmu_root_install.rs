//! Pure `#![no_std]` codec for the GMMU root-install RM controls
//! (roadmap §11.7 Item 2(b)), built as `RmTransport` requests
//! only: nothing here issues anything by itself and no caller is
//! wired. Issuance goes through `rm_link_transport::issue_control`
//! (live epoch re-read + journal-before-issue, fail-closed) when
//! a future kernel seat supplies transport/epoch/journal.
//!
//! Open-source citations (clean-room):
//! - SET id + params: linux-nouveau
//!   `drivers/gpu/drm/nouveau/nvkm/subdev/gsp/rm/r535/nvrm/vmm.h:96`
//!   and `:99-107`; OGKM
//!   `src/common/sdk/nvidia/inc/ctrl/ctrl0080/ctrl0080dma.h:809`
//!   and `:813-821` (identical layout).
//! - Client callsite: linux-nouveau `.../r535/vmm.c:136-148`
//!   sets `physAddress` = root page-table address, `numEntries`
//!   = root-level entry count, aperture = VIDMEM, `hVASpace`
//!   = vaspace object handle, then marks the vaspace external.
//! - Server side (OGKM): `deviceCtrlCmdDmaSetPageDirectory_IMPL`
//!   (`src/nvidia/generated/g_device_nvoc.h:271`),
//!   `gvaspaceExternalRootDirCommit`
//!   (`g_gpu_vaspace_nvoc.h:291`), GSP RPC params
//!   `..._v1E_05` (`g_rpc-structures.h:463`).
//! - UNSET/revoke counterpart: id `0x801814` (nouveau
//!   `vmm.h` UNSET define; OGKM `ctrl0080dma.h:859`), params
//!   `{hVASpace, subDeviceId}` 8 B (OGKM `:863-866`); semantics
//!   "restore an existing VA space to an RM-managed top-level
//!   page directory" for SHARED_MANAGEMENT vas spaces
//!   previously relocated externally (OGKM `:841-858`), with
//!   revoke at `g_gpu_vaspace_nvoc.h:301`.
//!
//! Layouts below are derived from the cited structs [A]:
//! SET 32 B — physAddress@0 (u64), numEntries@8, flags@12,
//! hVASpace@16, chId@20, subDeviceId@24, pasid@28.
//! UNSET 8 B — hVASpace@0, subDeviceId@4.
//!
//! Evidence: `[A]` citations above, `[V]` offline unit/contract/
//! fuzz tests. No [VM]/[H] claim; issuance remains gated on S2
//! approval in the kernel seat.

use super::rm_link_transport::{issue_control, EpochSource, JournalSink, RmLinkError, RmTransport};

/// `NV0080_CTRL_CMD_DMA_SET_PAGE_DIRECTORY` (nouveau vmm.h:96;
/// OGKM ctrl0080dma.h:809).
pub const CMD_DMA_SET_PAGE_DIRECTORY: u32 = 0x801813;
/// `NV0080_CTRL_CMD_DMA_UNSET_PAGE_DIRECTORY` (OGKM
/// ctrl0080dma.h:859; nouveau vmm.h UNSET define).
pub const CMD_DMA_UNSET_PAGE_DIRECTORY: u32 = 0x801814;

/// SET params size in bytes (derived layout above).
pub const SET_PAGE_DIRECTORY_PARAMS_SIZE: usize = 32;
/// UNSET params size in bytes.
pub const UNSET_PAGE_DIRECTORY_PARAMS_SIZE: usize = 8;

// Flags bit fields (nouveau vmm.h flags block; OGKM
// ctrl0080dma.h:823-839). Values are the 1:0 / 2:2 / 3:3 / 4:4 /
// 5:5 field encodings exactly as defined there.
pub const FLAGS_APERTURE_MASK: u32 = 0x3;
pub const FLAGS_APERTURE_VIDMEM: u32 = 0x0000_0000;
pub const FLAGS_APERTURE_SYSMEM_COH: u32 = 0x0000_0001;
pub const FLAGS_APERTURE_SYSMEM_NONCOH: u32 = 0x0000_0002;
pub const FLAGS_PRESERVE_PDES: u32 = 1 << 2;
pub const FLAGS_ALL_CHANNELS: u32 = 1 << 3;
pub const FLAGS_IGNORE_CHANNEL_BUSY: u32 = 1 << 4;
pub const FLAGS_EXTEND_VASPACE: u32 = 1 << 5;

/// Byte at `i`, or 0 when out of range (decode length-checks
/// first, so the fallback is defensive only; never panics).
fn byte_at(bytes: &[u8], i: usize) -> u8 {
    match bytes.get(i) {
        Some(b) => *b,
        None => 0,
    }
}

/// Assemble a little-endian u32 from 4 inspected bytes.
fn u32_at(bytes: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([
        byte_at(bytes, off),
        byte_at(bytes, off + 1),
        byte_at(bytes, off + 2),
        byte_at(bytes, off + 3),
    ])
}

/// Assemble a little-endian u64 from 8 inspected bytes.
fn u64_at(bytes: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        byte_at(bytes, off),
        byte_at(bytes, off + 1),
        byte_at(bytes, off + 2),
        byte_at(bytes, off + 3),
        byte_at(bytes, off + 4),
        byte_at(bytes, off + 5),
        byte_at(bytes, off + 6),
        byte_at(bytes, off + 7),
    ])
}

/// `NV0080_CTRL_DMA_SET_PAGE_DIRECTORY_PARAMS` (32 B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetPageDirectoryParams {
    pub phys_address: u64,
    pub num_entries: u32,
    pub flags: u32,
    pub h_vaspace: u32,
    pub ch_id: u32,
    /// ID+1, 0 for broadcast (header comment, both sources).
    pub sub_device_id: u32,
    pub pasid: u32,
}

impl SetPageDirectoryParams {
    pub const SIZE: usize = SET_PAGE_DIRECTORY_PARAMS_SIZE;

    /// Root-install builder mirroring the nouveau callsite
    /// (vmm.c:136-148): aperture = VIDMEM, all other flag bits
    /// clear, pasid = 0.
    pub fn for_root(
        phys_address: u64,
        num_entries: u32,
        h_vaspace: u32,
        ch_id: u32,
        sub_device_id: u32,
    ) -> Self {
        Self {
            phys_address,
            num_entries,
            flags: FLAGS_APERTURE_VIDMEM,
            h_vaspace,
            ch_id,
            sub_device_id,
            pasid: 0,
        }
    }

    /// Encode into `out` (exact-fit semantics, iterator writes
    /// only — no indexing). Returns bytes written (32).
    pub fn encode_to(&self, out: &mut [u8]) -> Result<usize, RmLinkError> {
        if out.len() < Self::SIZE {
            return Err(RmLinkError::BufferTooSmall {
                needed: Self::SIZE,
                have: out.len(),
            });
        }
        let fields = self
            .phys_address
            .to_le_bytes()
            .into_iter()
            .chain(self.num_entries.to_le_bytes())
            .chain(self.flags.to_le_bytes())
            .chain(self.h_vaspace.to_le_bytes())
            .chain(self.ch_id.to_le_bytes())
            .chain(self.sub_device_id.to_le_bytes())
            .chain(self.pasid.to_le_bytes());
        for (dst, src) in out.iter_mut().zip(fields) {
            *dst = src;
        }
        Ok(Self::SIZE)
    }

    /// Decode from exactly `SIZE` bytes; shorter input is a
    /// typed `BufferTooSmall`, longer input is also rejected
    /// (exact-size wire contract).
    pub fn decode_from(bytes: &[u8]) -> Result<Self, RmLinkError> {
        if bytes.len() != Self::SIZE {
            return Err(RmLinkError::BufferTooSmall {
                needed: Self::SIZE,
                have: bytes.len(),
            });
        }
        Ok(Self {
            phys_address: u64_at(bytes, 0),
            num_entries: u32_at(bytes, 8),
            flags: u32_at(bytes, 12),
            h_vaspace: u32_at(bytes, 16),
            ch_id: u32_at(bytes, 20),
            sub_device_id: u32_at(bytes, 24),
            pasid: u32_at(bytes, 28),
        })
    }
}

/// `NV0080_CTRL_DMA_UNSET_PAGE_DIRECTORY_PARAMS` (8 B): restore
/// an externally-rooted vaspace to RM-managed top-level PD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnsetPageDirectoryParams {
    pub h_vaspace: u32,
    /// ID+1, 0 for broadcast (header comment, both sources).
    pub sub_device_id: u32,
}

impl UnsetPageDirectoryParams {
    pub const SIZE: usize = UNSET_PAGE_DIRECTORY_PARAMS_SIZE;

    pub fn encode_to(&self, out: &mut [u8]) -> Result<usize, RmLinkError> {
        if out.len() < Self::SIZE {
            return Err(RmLinkError::BufferTooSmall {
                needed: Self::SIZE,
                have: out.len(),
            });
        }
        let fields = self
            .h_vaspace
            .to_le_bytes()
            .into_iter()
            .chain(self.sub_device_id.to_le_bytes());
        for (dst, src) in out.iter_mut().zip(fields) {
            *dst = src;
        }
        Ok(Self::SIZE)
    }

    pub fn decode_from(bytes: &[u8]) -> Result<Self, RmLinkError> {
        if bytes.len() != Self::SIZE {
            return Err(RmLinkError::BufferTooSmall {
                needed: Self::SIZE,
                have: bytes.len(),
            });
        }
        Ok(Self {
            h_vaspace: u32_at(bytes, 0),
            sub_device_id: u32_at(bytes, 4),
        })
    }
}

/// Issue SET_PAGE_DIRECTORY through the fail-closed path:
/// epoch re-read -> journal intent -> transport. Deny-by-default
/// by construction: no caller is wired in-tree; a future kernel
/// seat must supply all three collaborators explicitly.
pub fn issue_set_page_directory<T: RmTransport, E: EpochSource, J: JournalSink>(
    t: &mut T,
    epoch: &mut E,
    journal: &mut J,
    step_id: u16,
    params: &SetPageDirectoryParams,
    reply: &mut [u8],
) -> Result<usize, RmLinkError> {
    let mut buf = [0u8; SET_PAGE_DIRECTORY_PARAMS_SIZE];
    let n = params.encode_to(&mut buf)?;
    // n is encode_to's proven length (<= buf size); defensive
    // empty fallback keeps this index-free.
    let payload = match buf.get(..n) {
        Some(f) => f,
        None => &[],
    };
    issue_control(
        t,
        epoch,
        journal,
        step_id,
        CMD_DMA_SET_PAGE_DIRECTORY,
        payload,
        reply,
    )
}

/// Issue UNSET_PAGE_DIRECTORY through the same fail-closed path.
pub fn issue_unset_page_directory<T: RmTransport, E: EpochSource, J: JournalSink>(
    t: &mut T,
    epoch: &mut E,
    journal: &mut J,
    step_id: u16,
    params: &UnsetPageDirectoryParams,
    reply: &mut [u8],
) -> Result<usize, RmLinkError> {
    let mut buf = [0u8; UNSET_PAGE_DIRECTORY_PARAMS_SIZE];
    let n = params.encode_to(&mut buf)?;
    let payload = match buf.get(..n) {
        Some(f) => f,
        None => &[],
    };
    issue_control(
        t,
        epoch,
        journal,
        step_id,
        CMD_DMA_UNSET_PAGE_DIRECTORY,
        payload,
        reply,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SetPageDirectoryParams {
        SetPageDirectoryParams {
            phys_address: 0x0000_0001_0000_2000,
            num_entries: 0x1122_3344,
            flags: FLAGS_APERTURE_VIDMEM | FLAGS_PRESERVE_PDES,
            h_vaspace: 0xAABB_CCDD,
            ch_id: 0x0102_0304,
            sub_device_id: 7,
            pasid: 0xDEAD_BEEF,
        }
    }

    #[test]
    fn set_layout_offsets_and_golden_bytes() {
        let p = sample();
        let mut out = [0u8; 32];
        assert_eq!(p.encode_to(&mut out), Ok(32));
        // physAddress@0 u64 LE, numEntries@8, flags@12, hVASpace@16,
        // chId@20, subDeviceId@24, pasid@28 (derived layout).
        assert_eq!(&out[0..8], &0x0000_0001_0000_2000u64.to_le_bytes());
        assert_eq!(&out[8..12], &0x1122_3344u32.to_le_bytes());
        assert_eq!(&out[12..16], &(FLAGS_PRESERVE_PDES).to_le_bytes());
        assert_eq!(&out[16..20], &0xAABB_CCDDu32.to_le_bytes());
        assert_eq!(&out[20..24], &0x0102_0304u32.to_le_bytes());
        assert_eq!(&out[24..28], &7u32.to_le_bytes());
        assert_eq!(&out[28..32], &0xDEAD_BEEFu32.to_le_bytes());
        assert_eq!(SetPageDirectoryParams::decode_from(&out), Ok(p));
    }

    #[test]
    fn set_builder_vidmem_aperture_and_exact_fit() {
        let p = SetPageDirectoryParams::for_root(0x1000, 512, 0x42, 3, 1);
        assert_eq!(p.flags, FLAGS_APERTURE_VIDMEM);
        assert_eq!(p.flags & FLAGS_APERTURE_MASK, FLAGS_APERTURE_VIDMEM);
        assert_eq!(p.pasid, 0);
        let mut exact = [0u8; 32];
        assert_eq!(p.encode_to(&mut exact), Ok(32));
        let mut short = [0u8; 31];
        assert_eq!(
            p.encode_to(&mut short),
            Err(RmLinkError::BufferTooSmall {
                needed: 32,
                have: 31
            })
        );
        assert_eq!(
            SetPageDirectoryParams::decode_from(&short),
            Err(RmLinkError::BufferTooSmall {
                needed: 32,
                have: 31
            })
        );
        // Longer input also rejected (exact-size wire contract).
        let mut long = [0u8; 33];
        long[..32].copy_from_slice(&exact);
        assert_eq!(
            SetPageDirectoryParams::decode_from(&long),
            Err(RmLinkError::BufferTooSmall {
                needed: 32,
                have: 33
            })
        );
    }

    #[test]
    fn unset_layout_and_roundtrip() {
        let p = UnsetPageDirectoryParams {
            h_vaspace: 0x42,
            sub_device_id: 1,
        };
        let mut out = [0u8; 8];
        assert_eq!(p.encode_to(&mut out), Ok(8));
        assert_eq!(&out[0..4], &0x42u32.to_le_bytes());
        assert_eq!(&out[4..8], &1u32.to_le_bytes());
        assert_eq!(UnsetPageDirectoryParams::decode_from(&out), Ok(p));
        assert_eq!(
            UnsetPageDirectoryParams::decode_from(&out[..7]),
            Err(RmLinkError::BufferTooSmall { needed: 8, have: 7 })
        );
    }

    #[test]
    fn flag_constants_match_header_encodings() {
        assert_eq!(FLAGS_APERTURE_VIDMEM, 0);
        assert_eq!(FLAGS_APERTURE_SYSMEM_COH, 1);
        assert_eq!(FLAGS_APERTURE_SYSMEM_NONCOH, 2);
        assert_eq!(FLAGS_PRESERVE_PDES, 1 << 2);
        assert_eq!(FLAGS_ALL_CHANNELS, 1 << 3);
        assert_eq!(FLAGS_IGNORE_CHANNEL_BUSY, 1 << 4);
        assert_eq!(FLAGS_EXTEND_VASPACE, 1 << 5);
        assert_eq!(CMD_DMA_SET_PAGE_DIRECTORY, 0x801813);
        assert_eq!(CMD_DMA_UNSET_PAGE_DIRECTORY, 0x801814);
        assert_eq!(SetPageDirectoryParams::SIZE, 32);
        assert_eq!(UnsetPageDirectoryParams::SIZE, 8);
    }
}
