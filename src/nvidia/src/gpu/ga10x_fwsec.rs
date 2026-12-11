//! GA10x FWSEC (HS ucode from the VBIOS ROM): table/descriptor parsing, signature choice, FRTS command, DMEM patching.
//!
//! Evidence `[A]`: NVIDIA open-gpu-kernel-modules 620.85.02 `kern_vbios.c:44-201,401-690,913-1013` and
//! `kern_vbios_tu102.c:54-121,663-958`, `kernel_gsp_ga100.c:59` (fuse version). V3 descriptor mapping re-verified by me
//! against `kern_vbios.c:913-940`; the rest per a read-only subagent report. Synthetic-VBIOS offline tests only; NOT run
//! against a real VBIOS or hardware. Only V3 (boot-from-HS) descriptors are supported; V2 (boot-with-loader) is rejected.
//!
//! Deliberate deviations from NVIDIA: the DMEM patch bounds-checks the real write target
//! (`cmd_in_buffer_offset + len`) and fails if the mapper's input buffer is too small (NVIDIA only checks
//! `entry.dmemOffset + len` and merely logs the size problem).

use crate::gpu::ga10x_hs_falcon::HsUcode;

pub const BIT_HEADER_ID: u16 = 0xb8ff;
pub const BIT_TOKEN_FALCON_DATA: u8 = 0x70;
pub const APP_FIRMWARE_SEC_LIC: u8 = 0x05;
pub const APP_FWSEC_DBG: u8 = 0x45;
pub const APP_FWSEC_PROD: u8 = 0x85;
pub const DESC_V3_SIZE: usize = 44;
pub const SIG_SIZE: usize = 384;
pub const CMD_FRTS: u32 = 0x15;
pub const CMD_SB: u32 = 0x19;
pub const FRTS_CMD_SIZE: usize = 44;
const INTERFACE_ID_DMEM_MAPPER: u32 = 4;
const MAPPER_SIZE: usize = 64;
const MAPPER_CMD_IN_OFFSET: usize = 8;
const MAPPER_CMD_IN_SIZE: usize = 12;
const MAPPER_INIT_CMD: usize = 44;
/// `NV_PGC6_AON_FRTS_INPUT_WPR_SIZE_*_1MB_IN_4K` = 1 MiB in 4 KiB units.
const FRTS_REGION_SIZE_1MB_IN_4K: u32 = 0x100;
const FRTS_REGION_MEDIA_FB: u32 = 2;
const READ_VBIOS_FLAGS: u32 = 2;
/// `NV_FUSE_OPT_FPF_GSP_UCODE1_VERSION` base (GA100/GA10x), one register per ucode id.
pub const FUSE_GSP_UCODE1_VERSION: u32 = 0x0082_41c0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FwsecError {
    Truncated,
    NoBitHeader,
    NoFalconToken,
    NoUcodeEntry,
    /// Matching entry uses a descriptor version other than V3 (boot-from-HS).
    UnsupportedDesc {
        version: u8,
    },
    BadDesc,
    NoSignatureForFuse,
    NoDmemMapper,
    CmdDoesNotFit,
    BadCommand,
}

/// Parsed FWSEC V3 ucode metadata (offsets are into the VBIOS image).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FwsecUcode {
    pub hs: HsUcode,
    /// `RM_ALIGN_UP(StoredSize, 256)`: staged image size.
    pub size: u32,
    /// VBIOS offset of the stored image (`descOffset + descSize`): IMEM image then DMEM image, contiguous.
    pub image_offset: usize,
    /// VBIOS offset of the signature blob and its total size.
    pub sig_offset: usize,
    pub sig_total_size: usize,
    pub sig_count: u8,
    pub sig_versions: u16,
    pub interface_offset: u32,
}

fn u8_at(b: &[u8], o: usize) -> Result<u8, FwsecError> {
    b.get(o).copied().ok_or(FwsecError::Truncated)
}
fn u16_at(b: &[u8], o: usize) -> Result<u16, FwsecError> {
    let s = b
        .get(o..o.checked_add(2).ok_or(FwsecError::Truncated)?)
        .ok_or(FwsecError::Truncated)?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}
fn u32_at(b: &[u8], o: usize) -> Result<u32, FwsecError> {
    let s = b
        .get(o..o.checked_add(4).ok_or(FwsecError::Truncated)?)
        .ok_or(FwsecError::Truncated)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

const PCI_BLOCK: usize = 512;
const CODE_TYPE_VBIOS_BASE: u8 = 0x00;
const CODE_TYPE_VBIOS_EXT: u8 = 0xE0;

fn valid_pci_sig(sig: u32) -> bool {
    // "PCIR", "NPDS", "RGIS"
    matches!(sig, 0x5249_4350 | 0x5344_504E | 0x5349_4752)
}

/// `s_locateExpansionRoms`: walks the PCI expansion-ROM chain from `pci_offset` (0 for a plain ROM, the IFR size
/// otherwise) and returns `extRomOffset - baseRomSize` (0 when either image kind is missing). Uses the NPDE
/// sub-image length / last-image overrides exactly as `kern_vbios_tu102.c:380-490`.
pub fn expansion_rom_offset(rom: &[u8], pci_offset: usize) -> Result<usize, FwsecError> {
    let (mut cur, mut ext_off, mut base_size) = (pci_offset, 0usize, 0usize);
    for _ in 0..64 {
        let pcir = cur + usize::from(u16_at(rom, cur + 0x18)?);
        if !valid_pci_sig(u32_at(rom, pcir)?) {
            return Err(FwsecError::Truncated);
        }
        let mut last = u8_at(rom, pcir + 0x15)? & 0x80 != 0;
        let img_len = usize::from(u16_at(rom, pcir + 0x10)?);
        let mut sub_len = img_len;
        let ext = (pcir + usize::from(u16_at(rom, pcir + 0xa)?) + 0xf) & !0xf;
        if u32_at(rom, ext).ok() == Some(0x4544_504E) {
            let rev = u16_at(rom, ext + 4)?;
            if rev == 0x100 || rev == 0x101 {
                let ext_len = usize::from(u16_at(rom, ext + 6)?);
                sub_len = usize::from(u16_at(rom, ext + 8)?);
                if 0xa < ext_len {
                    last = u8_at(rom, ext + 0xa)? & 0x80 != 0;
                } else if sub_len < img_len {
                    last = false;
                }
            }
        }
        let code_type = u8_at(rom, pcir + 0x14)?;
        let size = sub_len * PCI_BLOCK;
        if ext_off == 0 && code_type == CODE_TYPE_VBIOS_EXT {
            ext_off = cur - pci_offset;
        } else if base_size == 0 && code_type == CODE_TYPE_VBIOS_BASE {
            base_size = size;
        }
        if last {
            break;
        }
        cur += size;
    }
    Ok(if ext_off > 0 && base_size > 0 {
        ext_off - base_size
    } else {
        0
    })
}

/// `s_vbiosFindBitHeader`: byte-wise scan for `0xB8FF` + `"BIT\0"` whose `HeaderSize` bytes sum to 0 mod 256.
pub fn find_bit_header(vbios: &[u8]) -> Result<usize, FwsecError> {
    let mut i = 0usize;
    // A candidate needs its full 12-byte header in bounds before any field is read.
    while let Some(h12) = vbios.get(i..i + 12) {
        if h12[0] == 0xff && h12[1] == 0xb8 && h12[2..6] == *b"BIT\0" {
            let hs = usize::from(h12[8]);
            if let Some(h) = vbios.get(i..i + hs) {
                if h.iter().fold(0u8, |a, &x| a.wrapping_add(x)) == 0 {
                    return Ok(i);
                }
            }
        }
        i += 1;
    }
    Err(FwsecError::NoBitHeader)
}

/// Parses the FWSEC V3 descriptor reachable from the BIT falcon-data token.
/// `expansion_rom_offset` is the offset of the ROM image holding the tables; `debug` selects FWSEC_DBG vs PROD.
pub fn parse_fwsec(
    vbios: &[u8],
    expansion_rom_offset: usize,
    bit_addr: usize,
    debug: bool,
) -> Result<FwsecUcode, FwsecError> {
    let hdr = bit_addr.checked_add(8).ok_or(FwsecError::NoFalconToken)?;
    let header_size = usize::from(u8_at(vbios, hdr)?);
    let token_size = usize::from(u8_at(
        vbios,
        hdr.checked_add(1).ok_or(FwsecError::NoFalconToken)?,
    )?);
    let entries = usize::from(u8_at(
        vbios,
        hdr.checked_add(2).ok_or(FwsecError::NoFalconToken)?,
    )?);
    if token_size < 6 {
        return Err(FwsecError::NoFalconToken);
    }
    for t in 0..entries {
        let tok = bit_addr
            .checked_add(header_size)
            .and_then(|v| v.checked_add(t.checked_mul(token_size)?))
            .ok_or(FwsecError::NoFalconToken)?;
        let (id, ver, size) = (
            u8_at(vbios, tok)?,
            u8_at(vbios, tok.saturating_add(1))?,
            u16_at(vbios, tok.saturating_add(2))?,
        );
        if id != BIT_TOKEN_FALCON_DATA || ver != 2 || size < 4 {
            continue;
        }
        let data_ptr = if token_size >= 8 {
            u32_at(vbios, tok.saturating_add(4))? as usize
        } else {
            usize::from(u16_at(vbios, tok.saturating_add(4))?)
        };
        let table = expansion_rom_offset.saturating_add(u32_at(vbios, data_ptr)? as usize);
        let (tver, ths, tes, tcount) = (
            u8_at(vbios, table)?,
            usize::from(u8_at(vbios, table.saturating_add(1))?),
            usize::from(u8_at(vbios, table.saturating_add(2))?),
            usize::from(u8_at(vbios, table.saturating_add(3))?),
        );
        if tver != 1 || ths < 6 || tes < 6 {
            continue;
        }
        for e in 0..tcount {
            let ent = table
                .saturating_add(ths)
                .saturating_add(e.saturating_mul(tes));
            let app = u8_at(vbios, ent)?;
            let ok = app == APP_FIRMWARE_SEC_LIC
                || (debug && app == APP_FWSEC_DBG)
                || (!debug && app == APP_FWSEC_PROD);
            if !ok {
                continue;
            }
            let desc =
                expansion_rom_offset.saturating_add(u32_at(vbios, ent.saturating_add(2))? as usize);
            let v_desc = u32_at(vbios, desc)?;
            if v_desc & 1 == 0 {
                continue;
            }
            let version = ((v_desc >> 8) & 0xff) as u8;
            let dsize = (v_desc >> 16) as usize;
            if version != 3 || dsize < DESC_V3_SIZE {
                return Err(FwsecError::UnsupportedDesc { version });
            }
            return parse_v3(vbios, desc, dsize);
        }
    }
    Err(FwsecError::NoUcodeEntry)
}

fn parse_v3(vbios: &[u8], desc: usize, dsize: usize) -> Result<FwsecUcode, FwsecError> {
    let stored = u32_at(vbios, desc + 4)?;
    let pkc = u32_at(vbios, desc + 8)?;
    let iface = u32_at(vbios, desc + 12)?;
    let imem_pa = u32_at(vbios, desc + 16)?;
    let imem_size = u32_at(vbios, desc + 20)?;
    let imem_va = u32_at(vbios, desc + 24)?;
    let dmem_pa = u32_at(vbios, desc + 28)?;
    let dmem_size = u32_at(vbios, desc + 32)?;
    let engine_mask = u32::from(u16_at(vbios, desc + 36)?);
    let ucode_id = u32::from(u8_at(vbios, desc + 38)?);
    let sig_count = u8_at(vbios, desc + 39)?;
    let sig_versions = u16_at(vbios, desc + 40)?;

    let size = stored.checked_add(255).ok_or(FwsecError::BadDesc)? & !255;
    let image_offset = desc + dsize;
    let data_offset = imem_size;
    // Sanity checks from `s_vbiosFillFlcnUcodeFromDescV3` (`kern_vbios.c:942-983`).
    let ok = image_offset + size as usize <= vbios.len()
        && imem_size <= size
        && data_offset < size
        && u64::from(data_offset) + u64::from(dmem_size) <= u64::from(size)
        && u64::from(data_offset) + u64::from(pkc) < u64::from(size)
        && u64::from(pkc) + SIG_SIZE as u64 <= u64::from(size);
    if !ok {
        return Err(FwsecError::BadDesc);
    }
    Ok(FwsecUcode {
        hs: HsUcode {
            imem_pa,
            imem_va,
            imem_size,
            code_offset: 0,
            dmem_pa,
            dmem_va: None,
            dmem_size,
            data_offset,
            hs_sig_dmem_addr: pkc,
            engine_id_mask: engine_mask,
            ucode_id,
        },
        size,
        image_offset,
        sig_offset: desc + DESC_V3_SIZE,
        sig_total_size: dsize - DESC_V3_SIZE,
        sig_count,
        sig_versions,
        interface_offset: iface,
    })
}

/// Fuse register address for `ucode_id` (`kgspReadUcodeFuseVersion_GA100`: index = id - 1, valid below 16).
pub const fn fuse_reg(ucode_id: u32) -> Option<u32> {
    if ucode_id == 0 || ucode_id > 16 {
        None
    } else {
        Some(FUSE_GSP_UCODE1_VERSION + 4 * (ucode_id - 1))
    }
}

/// Converts the raw fuse register to the version number (highest set bit + 1, 0 if none). Not masked to 15:0, as NVIDIA.
pub const fn fuse_version(raw: u32) -> u32 {
    if raw == 0 {
        0
    } else {
        32 - raw.leading_zeros()
    }
}

/// Offset of the signature for `fuse_version_val` inside the signature blob: `SIG_SIZE` x the count of set
/// `sig_versions` bits below the matching bit (`kern_vbios_tu102.c:864-891`).
pub fn signature_offset(
    sig_versions: u16,
    fuse_version_val: u32,
    sig_total_size: usize,
) -> Result<usize, FwsecError> {
    if fuse_version_val >= 16 {
        return Err(FwsecError::NoSignatureForFuse);
    }
    let want = 1u32 << fuse_version_val;
    let versions = u32::from(sig_versions);
    if want & versions == 0 {
        return Err(FwsecError::NoSignatureForFuse);
    }
    let below = (versions & (want - 1)).count_ones() as usize;
    let off = below * SIG_SIZE;
    if off + SIG_SIZE > sig_total_size {
        return Err(FwsecError::NoSignatureForFuse);
    }
    Ok(off)
}

/// Builds the 44-byte FRTS command: READ_VBIOS_DESC (24 B) then FRTS_REGION_DESC (20 B).
pub fn build_frts_cmd(frts_offset: u64) -> Result<[u8; FRTS_CMD_SIZE], FwsecError> {
    if frts_offset == 0 {
        return Err(FwsecError::BadCommand);
    }
    let mut c = [0u8; FRTS_CMD_SIZE];
    let words: [u32; 11] = [
        1,
        24,
        0,
        0, // gfwImageOffset (u64)
        0, // gfwImageSize
        READ_VBIOS_FLAGS,
        1,
        20,
        (frts_offset >> 12) as u32,
        FRTS_REGION_SIZE_1MB_IN_4K,
        FRTS_REGION_MEDIA_FB,
    ];
    for (dst, w) in c.as_chunks_mut::<4>().0.iter_mut().zip(words) {
        dst.copy_from_slice(&w.to_le_bytes());
    }
    Ok(c)
}

/// `s_vbiosPatchInterfaceData`: locates the DMEM mapper via the application interface table and writes `cmd` into its
/// command-in buffer, setting `init_cmd`. `dmem` is the staged DMEM image (length `dmem_size`).
pub fn patch_dmem_interface(
    dmem: &mut [u8],
    interface_offset: u32,
    cmd_id: u32,
    cmd: &[u8],
) -> Result<(), FwsecError> {
    if cmd_id != CMD_FRTS && cmd_id != CMD_SB {
        return Err(FwsecError::BadCommand);
    }
    let io = interface_offset as usize;
    let count = usize::from(u8_at(dmem, io + 3).map_err(|_| FwsecError::NoDmemMapper)?);
    if count < 2 {
        return Err(FwsecError::NoDmemMapper);
    }
    let mut mapper = None;
    for i in 0..count {
        let e = io + 4 + i * 8;
        let (id, off) = (
            u32_at(dmem, e).map_err(|_| FwsecError::NoDmemMapper)?,
            u32_at(dmem, e + 4).map_err(|_| FwsecError::NoDmemMapper)? as usize,
        );
        if id == INTERFACE_ID_DMEM_MAPPER && off + MAPPER_SIZE <= dmem.len() {
            mapper = Some(off); // NVIDIA keeps the last match
        }
    }
    let m = mapper.ok_or(FwsecError::NoDmemMapper)?;
    let cmd_off = u32_at(dmem, m + MAPPER_CMD_IN_OFFSET)? as usize;
    let cmd_cap = u32_at(dmem, m + MAPPER_CMD_IN_SIZE)? as usize;
    if cmd_cap < cmd.len()
        || cmd_off
            .checked_add(cmd.len())
            .is_none_or(|e| e > dmem.len())
    {
        return Err(FwsecError::CmdDoesNotFit);
    }
    // Both ranges were proven in-bounds by the mapper and capacity checks above.
    dmem.get_mut(m + MAPPER_INIT_CMD..m + MAPPER_INIT_CMD + 4)
        .ok_or(FwsecError::NoDmemMapper)?
        .copy_from_slice(&cmd_id.to_le_bytes());
    dmem.get_mut(cmd_off..cmd_off + cmd.len())
        .ok_or(FwsecError::CmdDoesNotFit)?
        .copy_from_slice(cmd); // panic-audit: guarded(dst range length is exactly cmd length)
    Ok(())
}

/// Builds the staged FWSEC-FRTS image: copies the stored image (IMEM then DMEM) out of the VBIOS, patches the
/// signature chosen by `raw_fuse` (the fuse register value, see [`fuse_reg`]) into DMEM at `hs_sig_dmem_addr`, and the
/// FRTS command into the DMEM interface. `out` must be at least `fw.size` bytes; returns the bytes used.
pub fn stage_frts_image(
    rom: &[u8],
    fw: &FwsecUcode,
    raw_fuse: u32,
    frts_offset: u64,
    out: &mut [u8],
) -> Result<usize, FwsecError> {
    stage_fwsec_image(rom, fw, raw_fuse, CMD_FRTS, frts_offset, out)
}

/// Like [`stage_frts_image`] for either FWSEC command. `CMD_SB` carries only the READ_VBIOS descriptor
/// (nouveau `nvkm_gsp_fwsec_patch`: the FRTS region descriptor is written for `CMD_FRTS` only).
pub fn stage_fwsec_image(
    rom: &[u8],
    fw: &FwsecUcode,
    raw_fuse: u32,
    cmd_id: u32,
    frts_offset: u64,
    out: &mut [u8],
) -> Result<usize, FwsecError> {
    let size = fw.size as usize;
    let imem = fw.hs.imem_size as usize;
    let dmem = fw.hs.dmem_size as usize;
    if out.len() < size || imem.checked_add(dmem).is_none_or(|t| t > size) {
        return Err(FwsecError::Truncated);
    }
    let src = rom
        .get(fw.image_offset..fw.image_offset + size)
        .ok_or(FwsecError::Truncated)?;
    out.get_mut(..size)
        .ok_or(FwsecError::Truncated)?
        .copy_from_slice(src); // panic-audit: guarded(dst and src both have length size)

    // Signature for this device's fuse version.
    let sig_off = signature_offset(fw.sig_versions, fuse_version(raw_fuse), fw.sig_total_size)?;
    let sig = rom
        .get(fw.sig_offset + sig_off..fw.sig_offset + sig_off + SIG_SIZE)
        .ok_or(FwsecError::Truncated)?;
    let dmem_img = out
        .get_mut(imem..imem + dmem)
        .ok_or(FwsecError::Truncated)?;
    let dst = fw.hs.hs_sig_dmem_addr as usize;
    dmem_img
        .get_mut(dst..dst + SIG_SIZE)
        .ok_or(FwsecError::Truncated)?
        .copy_from_slice(sig); // panic-audit: guarded(dst and sig both have length SIG_SIZE)

    // FRTS command into the DMEM mapper.
    let cmd = build_frts_cmd(if cmd_id == CMD_SB { 1 } else { frts_offset })?;
    let cmd = if cmd_id == CMD_SB {
        &cmd[..24]
    } else {
        &cmd[..]
    };
    patch_dmem_interface(dmem_img, fw.interface_offset, cmd_id, cmd)?;
    Ok(size)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec;
    use std::vec::Vec;

    fn put32(v: &mut [u8], o: usize, x: u32) {
        v[o..o + 4].copy_from_slice(&x.to_le_bytes());
    }

    #[test]
    fn bit_header_scan_stops_before_a_truncated_candidate() {
        // [V] A BIT signature whose 12-byte header runs off the end is never matched,
        // and a header whose `HeaderSize` overruns the image is rejected.
        let mut v = vec![0u8; 0x40];
        v.extend_from_slice(&[0xff, 0xb8, b'B', b'I', b'T', 0x00, 0, 0, 12, 8, 1, 0]);
        let sum = v[0x40..0x4c].iter().fold(0u8, |a, &x| a.wrapping_add(x));
        let last = v.len() - 1;
        v[last] = 0u8.wrapping_sub(sum);
        assert_eq!(find_bit_header(&v), Ok(0x40));
        for cut in (0x40 + 1..0x40 + 12).rev() {
            assert_eq!(find_bit_header(&v[..cut]), Err(FwsecError::NoBitHeader));
        }
        let mut oversized = v.clone();
        oversized[0x48] = 0xff; // HeaderSize 255 > remaining bytes
        assert_eq!(find_bit_header(&oversized), Err(FwsecError::NoBitHeader));
    }

    /// Builds a synthetic VBIOS: BIT header at 0x40 with one 0x70 token -> falcon data -> table -> V3 desc -> image.
    fn vbios(app: u8, desc_ver: u8) -> Vec<u8> {
        let mut v = vec![0u8; 0x4000];
        // BIT header at 0x40: id, "BIT\0", bcd, hdr size 12, token size 8, 1 token, checksum
        v[0x40..0x42].copy_from_slice(&[0xff, 0xb8]);
        v[0x42..0x46].copy_from_slice(b"BIT\0");
        v[0x48] = 12;
        v[0x49] = 8;
        v[0x4a] = 1;
        let sum = v[0x40..0x4c].iter().fold(0u8, |a, &x| a.wrapping_add(x));
        v[0x4b] = 0u8.wrapping_sub(sum);
        // token at 0x4c: id 0x70, ver 2, size 4, ptr 0x100
        v[0x4c] = 0x70;
        v[0x4d] = 2;
        v[0x4e] = 4;
        put32(&mut v, 0x50, 0x100);
        // falcon data at 0x100: table ptr 0x200
        put32(&mut v, 0x100, 0x200);
        // table at 0x200: ver 1, hdr 6, entry 6, count 2
        v[0x200..0x204].copy_from_slice(&[1, 6, 6, 2]);
        v[0x206] = 0x01; // entry 0: unrelated app id
        put32(&mut v, 0x208, 0x300);
        v[0x20c] = app; // entry 1
        put32(&mut v, 0x20e, 0x400);
        // V3 desc at 0x400: hdr = size 44+768, version, avail bit
        let dsize = (DESC_V3_SIZE + 2 * SIG_SIZE) as u32;
        put32(
            &mut v,
            0x400,
            (dsize << 16) | (u32::from(desc_ver) << 8) | 1,
        );
        put32(&mut v, 0x404, 0x700); // StoredSize
        put32(&mut v, 0x408, 0x20); // PKC data offset (dmem relative)
        put32(&mut v, 0x40c, 0x10); // interface offset
        put32(&mut v, 0x410, 0x0); // IMEMPhysBase
        put32(&mut v, 0x414, 0x200); // IMEMLoadSize
        put32(&mut v, 0x418, 0x100); // IMEMVirtBase
        put32(&mut v, 0x41c, 0x0); // DMEMPhysBase
        put32(&mut v, 0x420, 0x400); // DMEMLoadSize
        v[0x424..0x426].copy_from_slice(&4u16.to_le_bytes()); // engine mask
        v[0x426] = 7; // ucode id
        v[0x427] = 2; // sig count
        v[0x428..0x42a].copy_from_slice(&0b101u16.to_le_bytes()); // versions 0 and 2
        v
    }

    #[test]
    fn bit_header_needs_valid_checksum() {
        let mut v = vbios(APP_FWSEC_PROD, 3);
        assert_eq!(find_bit_header(&v), Ok(0x40));
        v[0x4b] ^= 1;
        assert_eq!(find_bit_header(&v), Err(FwsecError::NoBitHeader));
    }

    #[test]
    fn parses_v3_and_maps_fields() {
        let v = vbios(APP_FWSEC_PROD, 3);
        let f = parse_fwsec(&v, 0, 0x40, false).unwrap();
        assert_eq!(f.size, 0x700);
        assert_eq!(f.hs.imem_size, 0x200);
        assert_eq!(f.hs.data_offset, 0x200);
        assert_eq!(f.hs.dmem_va, None);
        assert_eq!(f.hs.hs_sig_dmem_addr, 0x20);
        assert_eq!((f.hs.ucode_id, f.hs.engine_id_mask), (7, 4));
        assert_eq!(f.image_offset, 0x400 + DESC_V3_SIZE + 2 * SIG_SIZE);
        assert_eq!(f.sig_total_size, 2 * SIG_SIZE);
        assert_eq!(f.interface_offset, 0x10);
    }

    #[test]
    fn entry_selection_follows_debug_flag() {
        let v = vbios(APP_FWSEC_DBG, 3);
        assert_eq!(
            parse_fwsec(&v, 0, 0x40, false),
            Err(FwsecError::NoUcodeEntry)
        );
        assert!(parse_fwsec(&v, 0, 0x40, true).is_ok());
        assert!(parse_fwsec(&vbios(APP_FIRMWARE_SEC_LIC, 3), 0, 0x40, false).is_ok());
    }

    #[test]
    fn v2_descriptor_is_rejected_and_bad_sizes_fail() {
        assert_eq!(
            parse_fwsec(&vbios(APP_FWSEC_PROD, 2), 0, 0x40, false),
            Err(FwsecError::UnsupportedDesc { version: 2 })
        );
        let mut v = vbios(APP_FWSEC_PROD, 3);
        put32(&mut v, 0x414, 0x800); // IMEM larger than the stored image
        assert_eq!(parse_fwsec(&v, 0, 0x40, false), Err(FwsecError::BadDesc));
    }

    #[test]
    fn signature_index_counts_lower_set_bits() {
        let total = 2 * SIG_SIZE;
        assert_eq!(signature_offset(0b101, 0, total), Ok(0));
        assert_eq!(signature_offset(0b101, 2, total), Ok(SIG_SIZE));
        assert_eq!(
            signature_offset(0b101, 1, total),
            Err(FwsecError::NoSignatureForFuse)
        );
        assert_eq!(
            signature_offset(0b101, 2, SIG_SIZE),
            Err(FwsecError::NoSignatureForFuse)
        );
    }

    #[test]
    fn fuse_helpers() {
        assert_eq!(fuse_reg(1), Some(0x0082_41c0));
        assert_eq!(fuse_reg(3), Some(0x0082_41c8));
        assert_eq!(fuse_reg(0), None);
        assert_eq!(fuse_reg(17), None);
        assert_eq!(
            (fuse_version(0), fuse_version(1), fuse_version(0b110)),
            (0, 1, 3)
        );
    }

    #[test]
    fn frts_command_layout() {
        let c = build_frts_cmd(0x1234_5000).unwrap();
        let w = |i: usize| u32::from_le_bytes(c[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!((w(0), w(1), w(5)), (1, 24, 2));
        assert_eq!((w(6), w(7), w(8), w(9), w(10)), (1, 20, 0x12345, 0x100, 2));
        assert_eq!(build_frts_cmd(0), Err(FwsecError::BadCommand));
    }

    fn dmem() -> Vec<u8> {
        let mut d = vec![0u8; 0x400];
        d[0x10..0x14].copy_from_slice(&[1, 4, 8, 2]); // header: ver, hdr size, entry size, count 2
        put32(&mut d, 0x14, 1); // entry 0: other interface
        put32(&mut d, 0x18, 0x100);
        put32(&mut d, 0x1c, INTERFACE_ID_DMEM_MAPPER);
        put32(&mut d, 0x20, 0x80); // mapper at 0x80
        put32(&mut d, 0x80 + MAPPER_CMD_IN_OFFSET, 0x200);
        put32(&mut d, 0x80 + MAPPER_CMD_IN_SIZE, 0x40);
        d
    }

    #[test]
    fn patches_command_into_mapper_buffer() {
        let mut d = dmem();
        let cmd = build_frts_cmd(0x10_0000).unwrap();
        patch_dmem_interface(&mut d, 0x10, CMD_FRTS, &cmd).unwrap();
        assert_eq!(&d[0x200..0x200 + 44], &cmd);
        assert_eq!(
            u32::from_le_bytes(
                d[0x80 + MAPPER_INIT_CMD..0x80 + MAPPER_INIT_CMD + 4]
                    .try_into()
                    .unwrap()
            ),
            CMD_FRTS
        );
    }

    #[test]
    fn patch_rejects_small_buffers_and_missing_mapper() {
        let cmd = build_frts_cmd(0x10_0000).unwrap();
        let mut d = dmem();
        put32(&mut d, 0x80 + MAPPER_CMD_IN_SIZE, 8);
        assert_eq!(
            patch_dmem_interface(&mut d, 0x10, CMD_FRTS, &cmd),
            Err(FwsecError::CmdDoesNotFit)
        );
        let mut d = dmem();
        put32(&mut d, 0x80 + MAPPER_CMD_IN_OFFSET, 0x3f0); // would overflow the image
        assert_eq!(
            patch_dmem_interface(&mut d, 0x10, CMD_FRTS, &cmd),
            Err(FwsecError::CmdDoesNotFit)
        );
        let mut d = dmem();
        put32(&mut d, 0x1c, 9);
        assert_eq!(
            patch_dmem_interface(&mut d, 0x10, CMD_FRTS, &cmd),
            Err(FwsecError::NoDmemMapper)
        );
        assert_eq!(
            patch_dmem_interface(&mut dmem(), 0x10, 0x99, &cmd),
            Err(FwsecError::BadCommand)
        );
    }

    /// The user's own RTX 3070 ROM read through the BAR0 PROM window by our driver (1 MiB, kept outside
    /// the repo; skips if absent). The BIT falcon-data pointer (0x705c3) resolves against base 0x16600.
    #[test]
    fn parses_real_3070_full_rom_when_present_on_linux_host() {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let path =
            std::path::Path::new(&home).join("nvdriver-ref/vbios/rtx3070-pny-196e-136e-full.rom");
        let Ok(rom) = std::fs::read(&path) else {
            return;
        };
        assert_eq!(find_bit_header(&rom), Ok(0x1b0));
        for debug in [false, true] {
            let r = parse_fwsec(&rom, 0x16600, 0x1b0, debug);
            assert!(r.is_ok(), "{r:?}");
        }
        // Stage the production image for a fuse register of 0b1 (version 1; the ROM's prod signature slot 0 is an
        // all-zero placeholder, slots 1 and 2 are real) and check the patches.
        assert_eq!(expansion_rom_offset(&rom, 0), Ok(0x16600));
        let fw = parse_fwsec(&rom, 0x16600, 0x1b0, false).unwrap();
        let mut out = vec![0u8; fw.size as usize];
        let n = stage_frts_image(&rom, &fw, 0b1, 0x7ff0_0000, &mut out).unwrap();
        assert_eq!(n, fw.size as usize);
        let dmem = &out[fw.hs.imem_size as usize..];
        // Signature landed where the descriptor says, and differs from the unpatched ROM bytes only there + cmd.
        let sig = &dmem[fw.hs.hs_sig_dmem_addr as usize..][..SIG_SIZE];
        assert!(sig.iter().any(|&b| b != 0));
        // The FRTS command is findable in DMEM (frts_offset >> 12 = 0x7ff00).
        let needle = (0x7ff0_0000u64 >> 12) as u32;
        assert!(dmem.windows(4).any(|w| w == needle.to_le_bytes()));
    }
}
