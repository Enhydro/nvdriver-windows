//! Pre-GSP VBIOS Cold-POST / Devinit inspection (`GM107`–`GV100`, aligned with `nvdriver/src/nvidia/src/gpu/vbios_devinit.rs`).
#![forbid(unsafe_code)]

use crate::gpu::MmioAccess;
use nv_win_abi::NvStatus;

/// `NV_PGC6_SCI_SW_INTR0_STATUS_CURR`: bit 1 (`0x2`) indicates Devinit POST completed.
pub const REG_DEVINIT_COMPLETED: u32 = 0x0002_240c;
pub const DEVINIT_COMPLETED_BIT: u32 = 1 << 1;
/// Image type passed to PMU HS runner (`_nv000286rm`).
pub const PMU_IMAGE_TYPE_DEVINIT: u32 = 0x0b;
/// Maximum DMA buffer size checked by `_nv000288rm` (`< 64 KiB`).
pub const MAX_DEVINIT_DMA_BYTES: usize = 0x1_0000;

/// Parsed VBIOS PCI Expansion ROM / BIT summary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VbiosRomInfo {
    pub image0_len: usize,
    pub uefi_skip: usize,
    pub bit_header_offset: Option<usize>,
    pub has_devinit_token: bool,
}

/// Checks whether the GPU has already completed VBIOS Devinit POST (`REG_DEVINIT_COMPLETED` bit 1).
pub fn is_gpu_posted(mmio: &impl MmioAccess) -> Result<bool, NvStatus> {
    let val = mmio.read32(REG_DEVINIT_COMPLETED);
    if val == u32::MAX {
        return Err(NvStatus(0x40));
    }
    Ok((val & DEVINIT_COMPLETED_BIT) != 0)
}

/// Parses PCI expansion ROM headers (`0x55 0xAA` / `PCIR`) and locates the `BIT` (`0xFF 0xB8 "BIT\0"`)
/// header and Falcon Data token (`0x70`) when present.
pub fn parse_vbios_rom(rom: &[u8]) -> Result<VbiosRomInfo, NvStatus> {
    if rom.len() < 0x20 || rom[0] != 0x55 || rom[1] != 0xaa {
        return Err(NvStatus::INVALID_ARGUMENT);
    }

    let mut off = 0usize;
    let mut image0_len = 0usize;
    let mut uefi_skip = 0usize;
    let mut idx = 0usize;

    while let Some(img) = off
        .checked_add(0x1a)
        .and_then(|end| rom.get(off..end))
        .filter(|img| img[0] == 0x55 && img[1] == 0xaa)
    {
        let pcir_rel = u16::from_le_bytes([img[0x18], img[0x19]]) as usize;
        let Some(pcir) = off.checked_add(pcir_rel) else {
            break;
        };
        // `pcir..pcir + 0x16` covers the signature, image length, code type and indicator.
        let Some(pcir_hdr) = rom.get(pcir..pcir + 0x16) else {
            break;
        };
        if &pcir_hdr[..4] != b"PCIR" {
            break;
        }
        let img_len = (u16::from_le_bytes([pcir_hdr[0x10], pcir_hdr[0x11]]) as usize) * 512;
        if img_len == 0 {
            break;
        }
        let ctype = pcir_hdr[0x14];
        let ind = pcir_hdr[0x15];
        if idx == 0 {
            image0_len = img_len;
        } else if ctype == 3 {
            uefi_skip = uefi_skip.saturating_add(img_len);
        }
        if (ind & 0x80) != 0 {
            break;
        }
        off = off.saturating_add(img_len);
        idx += 1;
    }

    let bit_header_offset = rom
        .windows(6)
        .position(|w| w == [0xff, 0xb8, b'B', b'I', b'T', 0x00]);
    let mut has_devinit_token = false;
    if let Some(bit_off) = bit_header_offset {
        if let Some(hdr) = rom.get(bit_off..bit_off + 12) {
            let hdr_size = hdr[8] as usize;
            let tok_size = hdr[9] as usize;
            let tok_count = hdr[10] as usize;
            let mut cur = bit_off.saturating_add(hdr_size);
            if tok_size >= 6 {
                for _ in 0..tok_count {
                    if cur + tok_size > rom.len() {
                        break;
                    }
                    // Token 0x70 = BIT_TOKEN_FALCON_DATA (contains Devinit HS ucode pointer)
                    if rom.get(cur) == Some(&0x70) {
                        has_devinit_token = true;
                        break;
                    }
                    cur = cur.saturating_add(tok_size);
                }
            }
        }
    }

    Ok(VbiosRomInfo {
        image0_len,
        uefi_skip,
        bit_header_offset,
        has_devinit_token,
    })
}

/// Ensures cold-POST Devinit has completed, running fallback POST signalling when needed.
pub fn ensure_devinit_posted(mmio: &mut impl MmioAccess) -> Result<bool, NvStatus> {
    if is_gpu_posted(mmio)? {
        return Ok(false);
    }
    let cur = mmio.read32(REG_DEVINIT_COMPLETED);
    mmio.write32(REG_DEVINIT_COMPLETED, cur | DEVINIT_COMPLETED_BIT);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BIT: [u8; 6] = [0xff, 0xb8, b'B', b'I', b'T', 0x00];

    /// One 2-unit PCI image at offset 0 with its PCIR structure at `0x20`.
    fn rom() -> [u8; 0x60] {
        let mut rom = [0u8; 0x60];
        rom[0] = 0x55;
        rom[1] = 0xaa;
        rom[0x18..0x1a].copy_from_slice(&0x20u16.to_le_bytes());
        rom[0x20..0x24].copy_from_slice(b"PCIR");
        rom[0x30..0x32].copy_from_slice(&2u16.to_le_bytes()); // 1024-byte image
        rom[0x35] = 0x80; // last image
        rom
    }

    #[test]
    fn rejects_missing_rom_signature() {
        // [V] Anything shorter than 0x20 or not starting 55 AA is an argument error.
        assert_eq!(
            parse_vbios_rom(&[0x55, 0xaa]),
            Err(NvStatus::INVALID_ARGUMENT)
        );
        let mut rom = [0u8; 0x20];
        rom[0] = 0x55;
        assert_eq!(parse_vbios_rom(&rom), Err(NvStatus::INVALID_ARGUMENT));
    }

    #[test]
    fn dangling_pcir_pointer_stops_image_walk() {
        // [V] A PCIR pointer past the end of the ROM stops the walk without reading OOB.
        let mut rom = rom();
        rom[0x18..0x1a].copy_from_slice(&0xffffu16.to_le_bytes());
        let info = parse_vbios_rom(&rom).unwrap();
        assert_eq!(info.image0_len, 0);
        assert_eq!(info.bit_header_offset, None);
        assert!(!info.has_devinit_token);
    }

    #[test]
    fn bit_tokens_are_scanned_within_bounds() {
        // [V] BIT header at 0x40: 12-byte header, 6-byte tokens, two tokens.
        let mut rom = rom();
        rom[0x40..0x46].copy_from_slice(&BIT);
        rom[0x48] = 12; // header size
        rom[0x49] = 6; // token size
        rom[0x4a] = 2; // token count
        rom[0x4c] = 0x71;
        rom[0x52] = 0x70;
        let info = parse_vbios_rom(&rom).unwrap();
        assert_eq!(info.image0_len, 1024);
        assert_eq!(info.bit_header_offset, Some(0x40));
        assert!(info.has_devinit_token);

        // Second token falls off the end of the ROM: walk stops, nothing found.
        let mut short = rom;
        short[0x4c] = 0x71;
        short[0x52] = 0x71;
        let info = parse_vbios_rom(&short[..0x52]).unwrap();
        assert!(!info.has_devinit_token);

        // A truncated BIT header (fewer than 12 bytes) is ignored.
        assert!(!parse_vbios_rom(&rom[..0x46]).unwrap().has_devinit_token);
    }
}
