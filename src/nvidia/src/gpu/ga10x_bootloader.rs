//! GA10x GSP RISC-V "bootloader" image (`bootloader-*.bin`) header parser.
//!
//! Evidence `[A]`: layout verified by byte inspection of the public Linux `ga102-bootloader-570.144.bin`
//! (offline only, NOT run on hardware). The 24-byte bin header is `{magic 0x10de, version, bin_size,
//! header_offset, data_offset, data_size}`; at `header_offset` sits an 84-byte `RM_RISCV_UCODE_DESC` of 21
//! little-endian words. Every offset in the descriptor is payload-relative, where the payload starts at
//! `data_offset` and is `data_size` bytes long. Field names follow the RM descriptor, snake_cased.
//!
//! All parsing is bounds-checked with checked arithmetic: any header field outside the blob is `Truncated`,
//! and any descriptor region that does not fit inside the payload is `BadLayout`.

const BIN_MAGIC: u32 = 0x10de;
const BIN_HDR_SIZE: usize = 24;
const DESC_WORDS: usize = 21;
const DESC_SIZE: usize = DESC_WORDS * 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootloaderError {
    /// An offset or size points outside the blob.
    Truncated,
    /// Internally inconsistent fields (bad magic, region outside the payload, offset+size overflow, ...).
    BadLayout,
}

/// `RM_RISCV_UCODE_DESC`: 21 consecutive u32 words. Offsets are payload-relative.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BootloaderDesc {
    pub version: u32,
    pub bootloader_offset: u32,
    pub bootloader_size: u32,
    pub bootloader_param_offset: u32,
    pub bootloader_param_size: u32,
    pub riscv_elf_offset: u32,
    pub riscv_elf_size: u32,
    pub app_version: u32,
    pub manifest_offset: u32,
    pub manifest_size: u32,
    pub monitor_data_offset: u32,
    pub monitor_data_size: u32,
    pub monitor_code_offset: u32,
    pub monitor_code_size: u32,
    pub b_is_monitor_enabled: u32,
    pub swbrom_code_offset: u32,
    pub swbrom_code_size: u32,
    pub swbrom_data_offset: u32,
    pub swbrom_data_size: u32,
    pub fb_reserved_size: u32,
    pub b_signed_as_code: u32,
}

/// Parsed bootloader image: where the payload sits in the file, plus the descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BootloaderImage {
    /// File offset / size of the payload inside the blob (`data_offset`, `data_size`).
    pub payload_file_offset: u32,
    pub payload_size: u32,
    pub desc: BootloaderDesc,
}

fn u32_at(b: &[u8], o: usize) -> Result<u32, BootloaderError> {
    let end = o.checked_add(4).ok_or(BootloaderError::Truncated)?;
    let s = b.get(o..end).ok_or(BootloaderError::Truncated)?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Parses the bin header and the RM_RISCV_UCODE_DESC it points at, and checks every region against the payload.
pub fn parse(blob: &[u8]) -> Result<BootloaderImage, BootloaderError> {
    if blob.len() < BIN_HDR_SIZE {
        return Err(BootloaderError::Truncated);
    }
    if u32_at(blob, 0)? != BIN_MAGIC {
        return Err(BootloaderError::BadLayout);
    }
    let header_offset = u32_at(blob, 12)? as usize;
    let data_offset = u32_at(blob, 16)?;
    let data_size = u32_at(blob, 20)?;

    // Descriptor must lie inside the blob.
    let desc_end = header_offset
        .checked_add(DESC_SIZE)
        .ok_or(BootloaderError::Truncated)?;
    if desc_end > blob.len() {
        return Err(BootloaderError::Truncated);
    }
    // Payload must lie inside the blob.
    let payload_end = (data_offset as usize)
        .checked_add(data_size as usize)
        .ok_or(BootloaderError::Truncated)?;
    if payload_end > blob.len() {
        return Err(BootloaderError::Truncated);
    }

    let mut f = [0u32; DESC_WORDS];
    for (i, slot) in f.iter_mut().enumerate() {
        *slot = u32_at(blob, header_offset + 4 * i)?;
    }
    let desc = BootloaderDesc {
        version: f[0],
        bootloader_offset: f[1],
        bootloader_size: f[2],
        bootloader_param_offset: f[3],
        bootloader_param_size: f[4],
        riscv_elf_offset: f[5],
        riscv_elf_size: f[6],
        app_version: f[7],
        manifest_offset: f[8],
        manifest_size: f[9],
        monitor_data_offset: f[10],
        monitor_data_size: f[11],
        monitor_code_offset: f[12],
        monitor_code_size: f[13],
        b_is_monitor_enabled: f[14],
        swbrom_code_offset: f[15],
        swbrom_code_size: f[16],
        swbrom_data_offset: f[17],
        swbrom_data_size: f[18],
        fb_reserved_size: f[19],
        b_signed_as_code: f[20],
    };

    // (offset, size) pairs that must always fit inside the payload.
    let fits = |off: u32, size: u32| off.checked_add(size).is_some_and(|e| e <= data_size);
    let mandatory = [
        (desc.bootloader_offset, desc.bootloader_size),
        (desc.bootloader_param_offset, desc.bootloader_param_size),
        (desc.manifest_offset, desc.manifest_size),
        (desc.monitor_data_offset, desc.monitor_data_size),
        (desc.monitor_code_offset, desc.monitor_code_size),
    ];
    if mandatory.iter().any(|&(o, s)| !fits(o, s)) {
        return Err(BootloaderError::BadLayout);
    }
    // Optional pairs are only checked when present (non-zero size).
    let optional = [
        (desc.riscv_elf_offset, desc.riscv_elf_size),
        (desc.swbrom_code_offset, desc.swbrom_code_size),
        (desc.swbrom_data_offset, desc.swbrom_data_size),
    ];
    if optional.iter().any(|&(o, s)| s != 0 && !fits(o, s)) {
        return Err(BootloaderError::BadLayout);
    }

    Ok(BootloaderImage {
        payload_file_offset: data_offset,
        payload_size: data_size,
        desc,
    })
}

impl BootloaderImage {
    /// The payload bytes (`data_size` bytes at `data_offset`). `parse` guarantees they are in range for the
    /// blob it parsed; an unrelated blob yields an empty slice instead of panicking.
    pub fn payload<'a>(&self, blob: &'a [u8]) -> &'a [u8] {
        let start = self.payload_file_offset as usize;
        start
            .checked_add(self.payload_size as usize)
            .and_then(|end| blob.get(start..end))
            .unwrap_or(&[])
    }

    /// A payload-relative `(offset, size)` region, or `None` if it does not fit inside the payload.
    pub fn region<'a>(&self, blob: &'a [u8], offset: u32, size: u32) -> Option<&'a [u8]> {
        let end = offset.checked_add(size)?;
        if end > self.payload_size {
            return None;
        }
        let start = (self.payload_file_offset as usize).checked_add(offset as usize)?;
        blob.get(start..start.checked_add(size as usize)?)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec;
    use std::vec::Vec;

    /// Descriptor words in struct order (see `BootloaderDesc`).
    const DESC_VALUES: [u32; DESC_WORDS] = [
        9, 0x200, 0x80, 0x280, 0x10, 0x300, 0x40, 3, 0x400, 0x100, 0x500, 0x100, 0x600, 0x200, 1,
        0x900, 0x20, 0xa00, 0x30, 0x6000, 0,
    ];

    fn put(v: &mut [u8], o: usize, x: u32) {
        v[o..o + 4].copy_from_slice(&x.to_le_bytes());
    }

    /// Descriptor word `idx` lives at `0x18 + 4 * idx`.
    fn set_desc(v: &mut [u8], idx: usize, x: u32) {
        put(v, 0x18 + 4 * idx, x);
    }

    /// Synthetic blob: bin header at 0, descriptor at 0x18, payload at 0x100 (0x1000 bytes), blob 0x1100 long.
    fn blob() -> Vec<u8> {
        let mut v = vec![0u8; 0x1100];
        put(&mut v, 0, 0x10de);
        put(&mut v, 4, 1);
        put(&mut v, 8, 0x1100);
        put(&mut v, 12, 0x18);
        put(&mut v, 16, 0x100);
        put(&mut v, 20, 0x1000);
        for (i, x) in DESC_VALUES.iter().enumerate() {
            set_desc(&mut v, i, *x);
        }
        // Distinctive payload bytes at the bootloader region (payload-relative 0x200).
        v[0x300..0x380].fill(0xc3);
        v
    }

    #[test]
    fn parses_synthetic_blob() {
        let b = blob();
        let img = parse(&b).unwrap();
        assert_eq!(img.payload_file_offset, 0x100);
        assert_eq!(img.payload_size, 0x1000);
        assert_eq!(
            img.desc,
            BootloaderDesc {
                version: 9,
                bootloader_offset: 0x200,
                bootloader_size: 0x80,
                bootloader_param_offset: 0x280,
                bootloader_param_size: 0x10,
                riscv_elf_offset: 0x300,
                riscv_elf_size: 0x40,
                app_version: 3,
                manifest_offset: 0x400,
                manifest_size: 0x100,
                monitor_data_offset: 0x500,
                monitor_data_size: 0x100,
                monitor_code_offset: 0x600,
                monitor_code_size: 0x200,
                b_is_monitor_enabled: 1,
                swbrom_code_offset: 0x900,
                swbrom_code_size: 0x20,
                swbrom_data_offset: 0xa00,
                swbrom_data_size: 0x30,
                fb_reserved_size: 0x6000,
                b_signed_as_code: 0,
            }
        );
        assert_eq!(img.payload(&b).len(), 0x1000);
        assert_eq!(img.region(&b, 0x200, 0x80), Some(&b[0x300..0x380]));
        assert!(img
            .region(&b, 0x200, 0x80)
            .unwrap()
            .iter()
            .all(|&x| x == 0xc3));
    }

    #[test]
    fn rejects_truncated_and_bad_magic() {
        assert_eq!(parse(&[0u8; 8]), Err(BootloaderError::Truncated));
        let b = blob();
        // Descriptor-carrying blob cut short of the payload end.
        assert_eq!(parse(&b[..0x1000]), Err(BootloaderError::Truncated));
        // Cut inside the descriptor.
        assert_eq!(parse(&b[..0x40]), Err(BootloaderError::Truncated));
        let mut b = blob();
        put(&mut b, 0, 0);
        assert_eq!(parse(&b), Err(BootloaderError::BadLayout));
    }

    #[test]
    fn rejects_header_offset_out_of_range() {
        let mut b = blob();
        put(&mut b, 12, 0x10d8); // 0x10d8 + 84 > 0x1100
        assert_eq!(parse(&b), Err(BootloaderError::Truncated));
        let mut b = blob();
        put(&mut b, 12, 0xffff_fff0);
        assert_eq!(parse(&b), Err(BootloaderError::Truncated));
    }

    #[test]
    fn rejects_region_past_payload() {
        // bootloader 0x200 + 0x1000 > data_size 0x1000.
        let mut b = blob();
        set_desc(&mut b, 2, 0x1000);
        assert_eq!(parse(&b), Err(BootloaderError::BadLayout));
        // monitor code 0x600 + 0xf00 > 0x1000.
        let mut b = blob();
        set_desc(&mut b, 13, 0xf00);
        assert_eq!(parse(&b), Err(BootloaderError::BadLayout));
    }

    #[test]
    fn rejects_offset_size_overflow() {
        // Mandatory pair: 0xffff_fff0 + 0x80 wraps u32.
        let mut b = blob();
        set_desc(&mut b, 1, 0xffff_fff0);
        assert_eq!(parse(&b), Err(BootloaderError::BadLayout));
        // Optional pair with non-zero size: overflow must be BadLayout, not a panic.
        let mut b = blob();
        set_desc(&mut b, 5, 0xffff_fff0);
        assert_eq!(parse(&b), Err(BootloaderError::BadLayout));
        // Optional pair with zero size is not checked, so an out-of-range offset is accepted.
        let mut b = blob();
        set_desc(&mut b, 5, 0xffff_ffff);
        set_desc(&mut b, 6, 0);
        assert!(parse(&b).is_ok());
    }

    #[test]
    fn region_lookup_respects_payload() {
        let b = blob();
        let img = parse(&b).unwrap();
        assert_eq!(img.region(&b, 0xf80, 0x100), None);
        assert_eq!(img.region(&b, 0xffff_ffff, 2), None);
        assert_eq!(img.region(&b, 0, 0x1000).map(|s| s.len()), Some(0x1000));
    }

    /// Real public Linux `ga102/gsp/bootloader-570.144.bin` (kept outside the repo).
    #[test]
    fn parses_real_ga102_bootloader_when_present() {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let path = std::path::Path::new(&home)
            .join("nvdriver-ref/firmware-linux/ga102-bootloader-570.144.bin");
        let Ok(blob) = std::fs::read(path) else {
            return;
        };
        let img = parse(&blob).unwrap();
        assert_eq!(img.payload_file_offset, 0x6c);
        assert_eq!(img.payload_size, 0x6000);
        assert_eq!(
            img.desc,
            BootloaderDesc {
                version: 5,
                bootloader_offset: 0x5000,
                bootloader_size: 0x880,
                bootloader_param_offset: 0x5880,
                bootloader_param_size: 0x10,
                riscv_elf_offset: 0,
                riscv_elf_size: 0,
                app_version: 0,
                manifest_offset: 0,
                manifest_size: 0x800,
                monitor_data_offset: 0x800,
                monitor_data_size: 0x1000,
                monitor_code_offset: 0x1800,
                monitor_code_size: 0x2900,
                b_is_monitor_enabled: 1,
                swbrom_code_offset: 0,
                swbrom_code_size: 0,
                swbrom_data_offset: 0,
                swbrom_data_size: 0,
                fb_reserved_size: 0x6000,
                b_signed_as_code: 0,
            }
        );
        assert_eq!(img.payload(&blob).len(), 0x6000);
    }
}
