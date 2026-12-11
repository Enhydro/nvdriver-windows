//! GA10x SEC2 "Booter" (load/unload) firmware image parser, signature selection and patching.
//!
//! Evidence `[A]`: nouveau `nvkm/falcon/ga102.c`/`ga100.c`/`fw.c`, `nvkm/subdev/gsp/ga102.c:42-92`,
//! `include/nvfw/{fw,hs}.h`; layout cross-checked on the public Linux `ga102/gsp/booter_load-570.144.bin`
//! (bin header `0x10de`, HS header v2 at 0x18, 2 x 384-byte production signatures, meta {fuse 1, engine 1, ucode 3},
//! payload = os_data 0x8a00 + 0x6200). Offline tests only; NOT run on hardware. The Windows R620 `ucodes_ga10x.bin`
//! container carries equivalent images but its slot index is still unmapped (see analysis 5k).
//!
//! All parsing is bounds-checked (nouveau is not): any offset/size outside the blob is `Truncated`/`BadLayout`.

use crate::gpu::ga10x_hs_falcon::HsUcode;

/// Fuse register bases selected by the engine-id bit (`ga100_flcn_fw_signature`), each indexed by `ucode_id - 1`.
pub const FUSE_ENGINE_BIT0: u32 = 0x0082_4140;
pub const FUSE_ENGINE_BIT2: u32 = 0x0082_4100;
pub const FUSE_ENGINE_BIT10: u32 = 0x0082_41c0;

const BIN_HDR_SIZE: usize = 24;
const HS_V2_SIZE: usize = 36;
const LOAD_V2_FIXED: usize = 20;
const APP_SIZE: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BooterError {
    /// An offset or size points outside the blob.
    Truncated,
    /// Internally inconsistent fields (zero signature count, no apps, patch outside payload, ...).
    BadLayout,
    /// Engine id has none of the known fuse bits.
    UnknownEngine(u32),
    /// Image fuse version is lower than the device fuse (revoked image).
    Revoked,
}

/// Parsed Booter image description; offsets are relative to the *payload* unless noted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BooterImage {
    /// File offset / size of the payload (code+data image) inside the blob.
    pub payload_file_offset: u32,
    pub payload_size: u32,
    pub imem_off: u32,
    pub imem_size: u32,
    pub dmem_off: u32,
    pub dmem_size: u32,
    /// Image offset at which the selected signature is written (payload-relative).
    pub sig_patch_loc: u32,
    /// File offset of the first production signature and the size of each.
    pub sig_file_offset: u32,
    pub sig_size: u32,
    pub sig_count: u32,
    pub fuse_ver: u32,
    pub engine_id: u32,
    pub ucode_id: u32,
}

fn u32_at(b: &[u8], o: usize) -> Result<u32, BooterError> {
    let s = b.get(o..o.checked_add(4).ok_or(BooterError::Truncated)?);
    let s = s.ok_or(BooterError::Truncated)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn off(b: &[u8], o: u32) -> Result<usize, BooterError> {
    let o = o as usize;
    if o > b.len() {
        Err(BooterError::Truncated)
    } else {
        Ok(o)
    }
}

/// Parses `bin_hdr -> hs_header_v2 -> {meta, patch words, load_header_v2}`.
pub fn parse(blob: &[u8]) -> Result<BooterImage, BooterError> {
    let hs_off = off(blob, u32_at(blob, 12)?)?;
    let data_off = u32_at(blob, 16)?;
    let data_size = u32_at(blob, 20)?;
    if blob.len() < BIN_HDR_SIZE {
        return Err(BooterError::Truncated);
    }
    let payload_end = (data_off as usize)
        .checked_add(data_size as usize)
        .ok_or(BooterError::Truncated)?;
    if payload_end > blob.len() {
        return Err(BooterError::Truncated);
    }
    // HS header v2.
    if hs_off
        .checked_add(HS_V2_SIZE)
        .ok_or(BooterError::Truncated)?
        > blob.len()
    {
        return Err(BooterError::Truncated);
    }
    let sig_prod_offset = u32_at(blob, hs_off)?;
    let sig_prod_size = u32_at(blob, hs_off + 4)?;
    let patch_loc_ptr = off(blob, u32_at(blob, hs_off + 8)?)?;
    let patch_sig_ptr = off(blob, u32_at(blob, hs_off + 12)?)?;
    let meta_ptr = off(blob, u32_at(blob, hs_off + 16)?)?;
    let num_sig_ptr = off(blob, u32_at(blob, hs_off + 24)?)?;
    let load_ptr = off(blob, u32_at(blob, hs_off + 28)?)?;

    let sig_patch_loc = u32_at(blob, patch_loc_ptr)?;
    let patch_sig = u32_at(blob, patch_sig_ptr)?;
    let sig_count = u32_at(blob, num_sig_ptr)?;
    let (fuse_ver, engine_id, ucode_id) = (
        u32_at(blob, meta_ptr)?,
        u32_at(blob, meta_ptr + 4)?,
        u32_at(blob, meta_ptr + 8)?,
    );
    if sig_count == 0 || sig_prod_size % sig_count != 0 {
        return Err(BooterError::BadLayout);
    }
    let sig_size = sig_prod_size / sig_count;
    let sig_file_offset = sig_prod_offset
        .checked_add(patch_sig)
        .ok_or(BooterError::Truncated)?;
    let sig_end = (sig_file_offset as usize)
        .checked_add(sig_prod_size as usize)
        .ok_or(BooterError::Truncated)?;
    if sig_end > blob.len() {
        return Err(BooterError::Truncated);
    }

    // Load header v2.
    let dmem_off = u32_at(blob, load_ptr + 8)?;
    let dmem_size = u32_at(blob, load_ptr + 12)?;
    let num_apps = u32_at(blob, load_ptr + 16)? as usize;
    if num_apps == 0 {
        return Err(BooterError::BadLayout);
    }
    let app0 = load_ptr
        .checked_add(LOAD_V2_FIXED)
        .ok_or(BooterError::Truncated)?;
    if app0.checked_add(APP_SIZE).ok_or(BooterError::Truncated)? > blob.len() {
        return Err(BooterError::Truncated);
    }
    let imem_off = u32_at(blob, app0)?;
    let imem_size = u32_at(blob, app0 + 4)?;

    // Regions and the signature destination must lie inside the payload.
    let inside = |o: u32, s: u32| o.checked_add(s).map(|e| e <= data_size).unwrap_or(false);
    if !inside(imem_off, imem_size)
        || !inside(dmem_off, dmem_size)
        || !inside(sig_patch_loc, sig_size)
        || sig_patch_loc < dmem_off
    {
        return Err(BooterError::BadLayout);
    }
    Ok(BooterImage {
        payload_file_offset: data_off,
        payload_size: data_size,
        imem_off,
        imem_size,
        dmem_off,
        dmem_size,
        sig_patch_loc,
        sig_file_offset,
        sig_size,
        sig_count,
        fuse_ver,
        engine_id,
        ucode_id,
    })
}

/// Fuse register holding the device's ucode version for this image (`ga100_flcn_fw_signature`).
pub fn fuse_reg(engine_id: u32, ucode_id: u32) -> Result<u32, BooterError> {
    if ucode_id == 0 || ucode_id > 16 {
        return Err(BooterError::BadLayout);
    }
    let base = if engine_id & 0x1 != 0 {
        FUSE_ENGINE_BIT0
    } else if engine_id & 0x4 != 0 {
        FUSE_ENGINE_BIT2
    } else if engine_id & 0x400 != 0 {
        FUSE_ENGINE_BIT10
    } else {
        return Err(BooterError::UnknownEngine(engine_id));
    };
    Ok(base + (ucode_id - 1) * 4)
}

/// Signature index: `fuse_ver - fls(raw)` when the fuse is non-zero (error if the image is older than the
/// fuse), else the last signature.
pub fn select_signature(
    raw_fuse: u32,
    image_fuse_ver: u32,
    sig_count: u32,
) -> Result<u32, BooterError> {
    let idx = if raw_fuse != 0 {
        let fls = 32 - raw_fuse.leading_zeros();
        if image_fuse_ver < fls {
            return Err(BooterError::Revoked);
        }
        image_fuse_ver - fls
    } else {
        sig_count.checked_sub(1).ok_or(BooterError::BadLayout)?
    };
    if idx >= sig_count {
        return Err(BooterError::BadLayout);
    }
    Ok(idx)
}

impl BooterImage {
    /// Copies signature `idx` from `blob` into `payload` (a mutable copy of the payload bytes).
    pub fn patch_signature(
        &self,
        blob: &[u8],
        payload: &mut [u8],
        idx: u32,
    ) -> Result<(), BooterError> {
        if idx >= self.sig_count || payload.len() < self.payload_size as usize {
            return Err(BooterError::BadLayout);
        }
        let src = (self.sig_file_offset as usize) + (idx as usize) * (self.sig_size as usize);
        let sig = blob
            .get(src..src + self.sig_size as usize)
            .ok_or(BooterError::Truncated)?;
        let dst = self.sig_patch_loc as usize;
        let end = dst.checked_add(sig.len()).ok_or(BooterError::BadLayout)?;
        if end > payload.len() {
            return Err(BooterError::BadLayout);
        }
        payload
            .get_mut(dst..end)
            .ok_or(BooterError::BadLayout)?
            .copy_from_slice(sig); // panic-audit: guarded(end is dst plus sig len and within payload)
        Ok(())
    }

    /// Falcon-side DMEM offset of the signature (`dmem_sign = loc - os_data_offset`), written to BROM PARAADDR(0).
    pub const fn dmem_sign(&self) -> u32 {
        self.sig_patch_loc - self.dmem_off
    }

    /// Maps onto the generic HS loader descriptor: IMEM/DMEM both load at falcon address 0 from the staged payload.
    /// `payload_pa` bases are supplied by the caller through the loader's `ucode_phys`.
    pub const fn hs_ucode(&self) -> HsUcode {
        HsUcode {
            imem_pa: 0,
            // nouveau `ga102_gsp_booter_ctor`: boot_addr = app[0].offset, loaded at falcon IMEM 0. The loader writes
            // BOOTVEC = imem_va and shifts the DMA source by it, so imem_va must be the app offset (VM run #9 showed
            // SEC2 halting without touching MAILBOX0 with BOOTVEC 0).
            imem_va: self.imem_off,
            imem_size: self.imem_size,
            code_offset: self.imem_off,
            dmem_pa: 0,
            dmem_va: Some(0),
            dmem_size: self.dmem_size,
            data_offset: self.dmem_off,
            hs_sig_dmem_addr: self.dmem_sign(),
            engine_id_mask: self.engine_id,
            ucode_id: self.ucode_id,
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec;
    use std::vec::Vec;

    fn put(v: &mut [u8], o: usize, x: u32) {
        v[o..o + 4].copy_from_slice(&x.to_le_bytes());
    }

    /// Synthetic blob mirroring the real layout: bin hdr, hs v2, sigs, words, load hdr, payload.
    fn blob() -> Vec<u8> {
        let mut v = vec![0u8; 0x1000];
        // bin header: header_offset 0x18, data_offset 0x400, data_size 0x400
        put(&mut v, 0, 0x10de);
        put(&mut v, 12, 0x18);
        put(&mut v, 16, 0x400);
        put(&mut v, 20, 0x400);
        // hs v2 at 0x18
        put(&mut v, 0x18, 0x40); // sig_prod_offset
        put(&mut v, 0x1c, 0x100); // sig_prod_size (2 x 0x80)
        put(&mut v, 0x20, 0x140); // patch_loc ptr
        put(&mut v, 0x24, 0x144); // patch_sig ptr
        put(&mut v, 0x28, 0x148); // meta ptr
        put(&mut v, 0x30, 0x154); // num_sig ptr
        put(&mut v, 0x34, 0x158); // load header ptr
        put(&mut v, 0x140, 0x300); // patch loc (payload relative)
        put(&mut v, 0x144, 0); // patch_sig
        put(&mut v, 0x148, 5); // fuse_ver
        put(&mut v, 0x14c, 1); // engine id
        put(&mut v, 0x150, 3); // ucode id
        put(&mut v, 0x154, 2); // num sigs
                               // load header v2 at 0x158: os_data_off 0x200, size 0x200, num_apps 1, app0 {0x100, 0x100}
        put(&mut v, 0x158 + 8, 0x200);
        put(&mut v, 0x158 + 12, 0x200);
        put(&mut v, 0x158 + 16, 1);
        put(&mut v, 0x158 + 20, 0x100);
        put(&mut v, 0x158 + 24, 0x100);
        // two signatures at 0x40: sig0 = 0xAA.., sig1 = 0xBB..
        v[0x40..0xc0].fill(0xaa);
        v[0xc0..0x140].fill(0xbb);
        v
    }

    #[test]
    fn parses_synthetic_blob() {
        let img = parse(&blob()).unwrap();
        assert_eq!(img.payload_file_offset, 0x400);
        assert_eq!((img.imem_off, img.imem_size), (0x100, 0x100));
        assert_eq!((img.dmem_off, img.dmem_size), (0x200, 0x200));
        assert_eq!(img.sig_patch_loc, 0x300);
        assert_eq!(
            (img.sig_file_offset, img.sig_size, img.sig_count),
            (0x40, 0x80, 2)
        );
        assert_eq!((img.fuse_ver, img.engine_id, img.ucode_id), (5, 1, 3));
        assert_eq!(img.dmem_sign(), 0x100);
        let hs = img.hs_ucode();
        assert_eq!(hs.hs_sig_dmem_addr, 0x100);
        assert_eq!(hs.code_offset, 0x100);
        assert_eq!(hs.imem_va, 0x100); // BOOTVEC
        assert_eq!(hs.data_offset, 0x200);
    }

    #[test]
    fn fuse_register_selection() {
        assert_eq!(fuse_reg(1, 3), Ok(0x0082_4140 + 8));
        assert_eq!(fuse_reg(4, 1), Ok(0x0082_4100));
        assert_eq!(fuse_reg(0x400, 2), Ok(0x0082_41c0 + 4));
        assert_eq!(fuse_reg(2, 1), Err(BooterError::UnknownEngine(2)));
        assert_eq!(fuse_reg(1, 0), Err(BooterError::BadLayout));
        assert_eq!(fuse_reg(1, 17), Err(BooterError::BadLayout));
    }

    #[test]
    fn signature_index_rules() {
        // fuse 0b101 -> fls 3; image fuse 5 -> idx 2 must be < count.
        assert_eq!(select_signature(0b101, 5, 3), Ok(2));
        assert_eq!(select_signature(0b1, 1, 2), Ok(0));
        assert_eq!(select_signature(0b1000, 3, 2), Err(BooterError::Revoked));
        assert_eq!(select_signature(0, 7, 2), Ok(1)); // unfused -> last
        assert_eq!(select_signature(0b1, 5, 2), Err(BooterError::BadLayout));
        assert_eq!(select_signature(0, 1, 0), Err(BooterError::BadLayout));
    }

    #[test]
    fn patches_selected_signature_into_payload() {
        let b = blob();
        let img = parse(&b).unwrap();
        let mut payload = b[0x400..0x800].to_vec();
        img.patch_signature(&b, &mut payload, 1).unwrap();
        assert!(payload[0x300..0x380].iter().all(|&x| x == 0xbb));
        assert!(payload[0x2ff] == 0 && payload[0x380] == 0);
        img.patch_signature(&b, &mut payload, 0).unwrap();
        assert!(payload[0x300..0x380].iter().all(|&x| x == 0xaa));
        assert_eq!(
            img.patch_signature(&b, &mut payload, 2),
            Err(BooterError::BadLayout)
        );
    }

    #[test]
    fn patch_beyond_payload_fails_closed() {
        // [V] A patch location whose signature would run past the payload is BadLayout.
        let b = blob();
        let mut img = parse(&b).unwrap();
        let payload_len = img.payload_size as usize;
        let mut payload = vec![0u8; payload_len];
        img.sig_patch_loc = (payload_len - 8) as u32;
        assert_eq!(
            img.patch_signature(&b, &mut payload, 0),
            Err(BooterError::BadLayout)
        );
        img.sig_patch_loc = u32::MAX;
        assert_eq!(
            img.patch_signature(&b, &mut payload, 0),
            Err(BooterError::BadLayout)
        );
    }

    #[test]
    fn rejects_malformed_blobs() {
        assert_eq!(parse(&[0u8; 8]), Err(BooterError::Truncated));
        let mut b = blob();
        put(&mut b, 20, 0x10000); // payload past end
        assert_eq!(parse(&b), Err(BooterError::Truncated));
        let mut b = blob();
        put(&mut b, 0x154, 0); // zero sigs
        assert_eq!(parse(&b), Err(BooterError::BadLayout));
        let mut b = blob();
        put(&mut b, 0x140, 0x3f0); // patch loc runs past payload
        assert_eq!(parse(&b), Err(BooterError::BadLayout));
        let mut b = blob();
        put(&mut b, 0x158 + 16, 0); // no apps
        assert_eq!(parse(&b), Err(BooterError::BadLayout));
        let mut b = blob();
        put(&mut b, 0x28, 0x5000); // meta pointer outside blob
        assert_eq!(parse(&b), Err(BooterError::Truncated));
    }

    /// Real public Linux `ga102/gsp/booter_load-570.144.bin` (decompressed copy kept outside the repo).
    #[test]
    fn parses_real_linux_ga102_booters_when_present() {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let dir = std::path::Path::new(&home).join("nvdriver-ref/firmware-linux");
        let Ok(load) = std::fs::read(dir.join("ga102-booter_load-570.144.bin")) else {
            return;
        };
        let img = parse(&load).unwrap();
        assert_eq!(img.payload_file_offset, 0x378);
        assert_eq!(img.payload_size, 0xec00);
        assert_eq!((img.sig_count, img.sig_size), (2, 0x180));
        assert_eq!((img.fuse_ver, img.engine_id, img.ucode_id), (1, 1, 3));
        assert_eq!((img.dmem_off, img.dmem_size), (0x8a00, 0x6200));
        assert_eq!((img.imem_off, img.imem_size), (0x100, 0x8900));
        assert_eq!(img.sig_patch_loc, 0x8a10);
        assert_eq!(img.dmem_sign(), 0x10);
        assert_eq!(fuse_reg(img.engine_id, img.ucode_id), Ok(0x0082_4148));
        let mut payload = load[0x378..0x378 + 0xec00].to_vec();
        let idx = select_signature(0, img.fuse_ver, img.sig_count).unwrap();
        img.patch_signature(&load, &mut payload, idx).unwrap();
        // Unload image parses too.
        if let Ok(unload) = std::fs::read(dir.join("ga102-booter_unload-570.144.bin")) {
            let u = parse(&unload).unwrap();
            assert_eq!(u.payload_size, 0x9d00);
            assert_eq!(u.sig_count, 2);
        }
    }
}
