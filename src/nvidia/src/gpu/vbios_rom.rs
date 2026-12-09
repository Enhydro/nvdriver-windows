//! VBIOS PROM window reader (BAR0 `0x300000`), register level.
//!
//! Evidence `[A]`: nouveau `nvkm/subdev/bios/shadowrom.c` (PROM read, IFR header handling, 1 MiB window) and
//! `nvkm/subdev/pci/base.c:66` (ROM shadow = PCI config dword `0x50` bit 0, reached through the BAR0 config mirror
//! `0x88000`, `pci/gp100.c:34`). Offline fake-MMIO tests only; NOT run on hardware.
//!
//! Used to obtain the *whole* VBIOS (the sysfs `rom` file stops at the last PCI image and misses the extended
//! image that holds the FWSEC falcon-ucode table on GA10x).

use crate::gpu::MmioAccess;

pub const PROM_BASE: u32 = 0x0030_0000;
/// PROM window size nouveau enforces.
pub const PROM_WINDOW: u32 = 0x0010_0000;
/// BAR0 mirror of PCI config dword `0x50`; bit 0 = ROM shadow (1 = the PROM window is hidden).
pub const CFG_ROM_SHADOW: u32 = 0x0008_8000 + 0x50;
pub const IFR_SIGNATURE: u32 = 0x4947_564e; // "NVGI"
pub const ROM_DIRECTORY_ID: u32 = 0x4452_4652; // "RFRD"

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RomError {
    /// Window reads as all-ones / is not a PCI ROM even with shadow disabled.
    NoRom,
    UnsupportedIfr(u8),
    BadRomDirectory,
    BadOffset(u32),
    /// Requested range falls outside the PROM window.
    OutOfWindow,
}

/// An opened PROM window; `restore` must be passed to [`finish`] to put the shadow bit back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Prom {
    /// Offset of the PCI ROM header inside the window (non-zero when an IFR header precedes it).
    pub pci_rom_offset: u32,
    /// Original config dword `0x50` if we changed it.
    pub restore: Option<u32>,
}

fn looks_like_rom(first: u32) -> bool {
    first == IFR_SIGNATURE || (first & 0xffff) == 0xaa55
}

/// Opens the PROM window: leaves config untouched if the ROM is already visible, otherwise clears the shadow bit
/// (as nouveau does), then resolves an optional IFR header to the real PCI ROM offset.
pub fn open<M: MmioAccess>(m: &mut M) -> Result<Prom, RomError> {
    let mut restore = None;
    if !looks_like_rom(m.read32(PROM_BASE)) {
        let cfg = m.read32(CFG_ROM_SHADOW);
        m.write32(CFG_ROM_SHADOW, cfg & !1);
        restore = Some(cfg);
        if !looks_like_rom(m.read32(PROM_BASE)) {
            finish(
                m,
                &Prom {
                    pci_rom_offset: 0,
                    restore,
                },
            );
            return Err(RomError::NoRom);
        }
    }
    let mut prom = Prom {
        pci_rom_offset: 0,
        restore,
    };
    if m.read32(PROM_BASE) == IFR_SIGNATURE {
        match ifr_rom_offset(m) {
            Ok(off) => prom.pci_rom_offset = off,
            Err(e) => {
                finish(m, &prom);
                return Err(e);
            }
        }
    }
    Ok(prom)
}

fn ifr_rom_offset<M: MmioAccess>(m: &M) -> Result<u32, RomError> {
    let fixed1 = m.read32(PROM_BASE + 4);
    let version = ((fixed1 >> 8) & 0xff) as u8;
    let off = match version {
        1 | 2 => {
            let data_size = (fixed1 >> 16) & 0x7fff;
            m.read32(PROM_BASE + data_size + 4)
        }
        3 => {
            let data_size = m.read32(PROM_BASE + 8) & 0x000f_ffff;
            let dir = m.read32(PROM_BASE + data_size).wrapping_add(4096);
            if dir >= PROM_WINDOW || m.read32(PROM_BASE + dir) != ROM_DIRECTORY_ID {
                return Err(RomError::BadRomDirectory);
            }
            m.read32(PROM_BASE + dir + 8)
        }
        v => return Err(RomError::UnsupportedIfr(v)),
    };
    if off >= PROM_WINDOW || (m.read32(PROM_BASE + off) & 0xffff) != 0xaa55 {
        return Err(RomError::BadOffset(off));
    }
    Ok(off)
}

/// Reads one dword at `offset` bytes from the start of the PCI ROM (4-byte aligned).
pub fn read_dword<M: MmioAccess>(m: &M, prom: &Prom, offset: u32) -> Result<u32, RomError> {
    let abs = prom
        .pci_rom_offset
        .checked_add(offset)
        .ok_or(RomError::OutOfWindow)?;
    if abs & 3 != 0 || abs.checked_add(4).ok_or(RomError::OutOfWindow)? > PROM_WINDOW {
        return Err(RomError::OutOfWindow);
    }
    Ok(m.read32(PROM_BASE + abs))
}

/// Largest readable length from the PCI ROM start.
pub fn max_len(prom: &Prom) -> u32 {
    PROM_WINDOW.saturating_sub(prom.pci_rom_offset)
}

/// Restores the ROM shadow bit if [`open`] changed it.
pub fn finish<M: MmioAccess>(m: &mut M, prom: &Prom) {
    if let Some(cfg) = prom.restore {
        m.write32(CFG_ROM_SHADOW, cfg);
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec;
    use std::vec::Vec;

    struct Fake {
        window: Vec<u8>,
        cfg50: u32,
        writes: Vec<(u32, u32)>,
    }
    impl Fake {
        fn new(window: Vec<u8>, cfg50: u32) -> Self {
            Self {
                window,
                cfg50,
                writes: Vec::new(),
            }
        }
    }
    impl MmioAccess for Fake {
        fn read32(&self, o: u32) -> u32 {
            if o == CFG_ROM_SHADOW {
                return self.cfg50;
            }
            if (PROM_BASE..PROM_BASE + PROM_WINDOW).contains(&o) {
                if self.cfg50 & 1 != 0 {
                    return 0xffff_ffff; // shadowed
                }
                let i = (o - PROM_BASE) as usize;
                return self
                    .window
                    .get(i..i + 4)
                    .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
                    .unwrap_or(0xffff_ffff);
            }
            0
        }
        fn write32(&mut self, o: u32, v: u32) {
            self.writes.push((o, v));
            if o == CFG_ROM_SHADOW {
                self.cfg50 = v;
            }
        }
    }

    fn rom(len: usize) -> Vec<u8> {
        let mut v = vec![0u8; len];
        v[0] = 0x55;
        v[1] = 0xaa;
        v
    }

    #[test]
    fn visible_rom_is_read_without_touching_config() {
        let mut f = Fake::new(rom(0x1000), 0);
        let p = open(&mut f).unwrap();
        assert_eq!(p.pci_rom_offset, 0);
        assert_eq!(p.restore, None);
        assert_eq!(read_dword(&f, &p, 0).unwrap() & 0xffff, 0xaa55);
        finish(&mut f, &p);
        assert!(f.writes.is_empty());
    }

    #[test]
    fn shadowed_rom_clears_bit_then_restores_original() {
        let mut f = Fake::new(rom(0x1000), 0x1234_5679);
        let p = open(&mut f).unwrap();
        assert_eq!(p.restore, Some(0x1234_5679));
        assert_eq!(f.cfg50, 0x1234_5678);
        finish(&mut f, &p);
        assert_eq!(f.cfg50, 0x1234_5679);
    }

    #[test]
    fn no_rom_restores_config_and_errors() {
        let mut f = Fake::new(vec![0u8; 0x1000], 1);
        assert_eq!(open(&mut f), Err(RomError::NoRom));
        assert_eq!(f.cfg50, 1);
    }

    #[test]
    fn ifr_v1_offset_is_resolved() {
        let mut w = vec![0u8; 0x4000];
        w[0..4].copy_from_slice(&IFR_SIGNATURE.to_le_bytes());
        // version 1, data_size 0x20 -> offset dword at 0x24
        w[4..8].copy_from_slice(&((0x20u32 << 16) | (1 << 8)).to_le_bytes());
        w[0x24..0x28].copy_from_slice(&0x1000u32.to_le_bytes());
        w[0x1000] = 0x55;
        w[0x1001] = 0xaa;
        let mut f = Fake::new(w, 0);
        let p = open(&mut f).unwrap();
        assert_eq!(p.pci_rom_offset, 0x1000);
        assert_eq!(read_dword(&f, &p, 0).unwrap() & 0xffff, 0xaa55);
        assert_eq!(max_len(&p), PROM_WINDOW - 0x1000);
    }

    #[test]
    fn ifr_v3_uses_rom_directory() {
        let mut w = vec![0u8; 0x4000];
        w[0..4].copy_from_slice(&IFR_SIGNATURE.to_le_bytes());
        w[4..8].copy_from_slice(&(3u32 << 8).to_le_bytes());
        w[8..12].copy_from_slice(&0x40u32.to_le_bytes()); // data_size
        w[0x40..0x44].copy_from_slice(&0x100u32.to_le_bytes()); // dir = 0x100 + 4096
        let dir = 0x100 + 4096;
        w[dir..dir + 4].copy_from_slice(&ROM_DIRECTORY_ID.to_le_bytes());
        w[dir + 8..dir + 12].copy_from_slice(&0x2000u32.to_le_bytes());
        w[0x2000] = 0x55;
        w[0x2001] = 0xaa;
        let mut f = Fake::new(w, 0);
        assert_eq!(open(&mut f).unwrap().pci_rom_offset, 0x2000);
    }

    #[test]
    fn bad_ifr_directory_and_unknown_version_are_rejected() {
        let mut w = vec![0u8; 0x4000];
        w[0..4].copy_from_slice(&IFR_SIGNATURE.to_le_bytes());
        w[4..8].copy_from_slice(&(9u32 << 8).to_le_bytes());
        assert_eq!(
            open(&mut Fake::new(w.clone(), 0)),
            Err(RomError::UnsupportedIfr(9))
        );
        w[4..8].copy_from_slice(&(3u32 << 8).to_le_bytes());
        assert_eq!(open(&mut Fake::new(w, 0)), Err(RomError::BadRomDirectory));
    }

    #[test]
    fn reads_outside_the_window_or_unaligned_fail() {
        let mut f = Fake::new(rom(0x1000), 0);
        let p = open(&mut f).unwrap();
        assert_eq!(read_dword(&f, &p, PROM_WINDOW), Err(RomError::OutOfWindow));
        assert_eq!(read_dword(&f, &p, 2), Err(RomError::OutOfWindow));
        assert_eq!(read_dword(&f, &p, u32::MAX - 1), Err(RomError::OutOfWindow));
        assert!(read_dword(&f, &p, PROM_WINDOW - 4).is_ok());
    }
}
