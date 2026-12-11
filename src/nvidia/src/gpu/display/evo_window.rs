#![forbid(unsafe_code)]

//! Bounded EVO Window-channel XRGB8888 packet encoders.
//!
//! REA evidence is from the sibling nvdriver method encoder. This is packet encoding only;
//! it does not allocate RM objects, map a WDDM allocation, submit a channel, or prove scanout.

/// Errors are returned before any packet is written when input or output bounds are invalid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeError {
    BufferTooSmall,
    InvalidDimensions,
    InvalidPitch,
    InvalidAddress,
    InvalidAperture,
}

/// XRGB surface geometry and already-resolved hardware ownership/control values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct XrgbSurface {
    pub width: u16,
    pub height: u16,
    pub crop_width: u16,
    pub crop_height: u16,
    pub output_width: u16,
    pub output_height: u16,
    /// Byte pitch. Must be 64-byte aligned and fit the reference method field.
    pub pitch_bytes: u32,
    /// Payload for `WINDOW_SET_CONTROL`; caller must provide a REA-validated value.
    pub control: u32,
    /// Payload for Window `UPDATE`; caller must provide a REA-validated value.
    pub update_flags: u32,
}

// source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:inc_method_hdr
const fn method_header(method_byte_offset: u32) -> u32 {
    (1 << 18) | (method_byte_offset & 0xfffc)
}

// source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:WIN_SET_CONTROL, WIN_SET_SIZE, WIN_SET_CROPPED_SIZE_IN, WIN_SET_SIZE_OUT, WIN_SET_STORAGE, WIN_SET_PARAMS, WIN_SET_PLANAR_STORAGE_0, WIN_UPDATE
const WIN_SET_CONTROL: u32 = 0x0308;
const WIN_SET_SIZE: u32 = 0x0224;
const WIN_SET_CROPPED_SIZE_IN: u32 = 0x0298;
const WIN_SET_SIZE_OUT: u32 = 0x02a4;
const WIN_SET_STORAGE: u32 = 0x0228;
const WIN_SET_PARAMS: u32 = 0x022c;
const WIN_SET_PLANAR_STORAGE_0: u32 = 0x0230;
const WIN_SET_CTX_DMA_ISO_0: u32 = 0x0240;
const WIN_SET_OFFSET_ISO_0: u32 = 0x0260;
// source: clc67e.h:53–56; clca7e.h:53–56
const NVC67E_UPDATE: u32 = 0x0200;
const NVCA7E_UPDATE: u32 = 0x0200;
const NVC67E_UPDATE_RELEASE_ELV_TRUE: u32 = 1;
const NVCA7E_UPDATE_RELEASE_ELV_TRUE: u32 = 1;

pub(super) fn release_elv(blackwell: bool) -> u32 {
    if blackwell {
        NVCA7E_UPDATE_RELEASE_ELV_TRUE
    } else {
        NVC67E_UPDATE_RELEASE_ELV_TRUE
    }
}

// source: clca7e.h:NVCA7E_SET_SURFACE_ADDRESS_HI_ISO, NVCA7E_SET_SURFACE_ADDRESS_LO_ISO
const CA7E_SET_SURFACE_ADDR_HI_ISO_0: u32 = 0x0658;
const CA7E_SET_SURFACE_ADDR_LO_ISO_0: u32 = 0x0670;

// source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:DRM_FORMAT_XRGB8888, drm_fourcc_to_nvdisp_format
const XRGB8888_NV_FORMAT: u32 = 0xe6;
// source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:pack_win_storage (C6+ pitch mode)
const PITCH_STORAGE_C6_PLUS: u32 = 0;
// source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:pack_win_planar_storage
const PLANAR_PITCH_SHIFT: u32 = 6;
const PLANAR_PITCH_MAX: u32 = 0x1fff;
// source: clca7e.h:NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_ADDRESS_LO, _KIND_PITCH, _ENABLE_ENABLE
const CA7E_ADDR_LO_MASK: u32 = !0xf;
const CA7E_ADDR_PITCH_ENABLED: u32 = 1;

// source: clca7e.h:NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_TARGET and its four enums (shifted into bits 3:2)
pub const CA7E_APERTURE_IOVA: u32 = 0x0;
pub const CA7E_APERTURE_PHYSICAL_NVM: u32 = 0x4;
pub const CA7E_APERTURE_PHYSICAL_PCI: u32 = 0x8;
pub const CA7E_APERTURE_PHYSICAL_PCI_COHERENT: u32 = 0xc;

// source: clc67e.h:324–327,356; clca7e.h:344–347,376
const NVC67E_SET_INTERLOCK_FLAGS: u32 = 0x0370;
const NVC67E_SET_WINDOW_INTERLOCK_FLAGS: u32 = 0x0374;
const NVCA7E_SET_INTERLOCK_FLAGS: u32 = 0x0370;
const NVCA7E_SET_WINDOW_INTERLOCK_FLAGS: u32 = 0x0374;
const NVCA7E_SET_INTERLOCK_FLAGS_INTERLOCK_WITH_CORE_ENABLE: u32 = 1;

pub(super) fn interlock(blackwell: bool, selected_window: Option<u8>) -> Option<[u32; 4]> {
    let (flags, windows) = if blackwell {
        (
            NVCA7E_SET_INTERLOCK_FLAGS,
            NVCA7E_SET_WINDOW_INTERLOCK_FLAGS,
        )
    } else {
        (
            NVC67E_SET_INTERLOCK_FLAGS,
            NVC67E_SET_WINDOW_INTERLOCK_FLAGS,
        )
    };
    // source: nvkms-evo3.c:2865–2893. The paired mask includes the participating Window.
    let (core, window) = match selected_window {
        Some(index) => (
            NVCA7E_SET_INTERLOCK_FLAGS_INTERLOCK_WITH_CORE_ENABLE,
            1u32.checked_shl(u32::from(index))?,
        ),
        None => (0, 0),
    };
    Some([method_header(flags), core, method_header(windows), window])
}

/// CA7E log2 height in GOBs and plane pitch in block units supplied by the allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockLinear {
    pub log2_gob_height: u8,
    pub pitch_blocks: u16,
}

// source: clca7e.h:872–874 (unshifted KIND field value)
const NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_KIND_BLOCKLINEAR: u32 = 1;
// source: clca7e.h:127–133
const NVCA7E_SET_STORAGE_BLOCK_HEIGHT_NVD_BLOCK_HEIGHT_THIRTYTWO_GOBS: u8 = 5;

fn validate(surface: &XrgbSurface, out_words: usize, need: usize) -> Result<(), EncodeError> {
    if out_words < need {
        return Err(EncodeError::BufferTooSmall);
    }
    if surface.width == 0
        || surface.height == 0
        || surface.crop_width == 0
        || surface.crop_height == 0
        || surface.output_width == 0
        || surface.output_height == 0
        || surface.crop_width > 0x7fff
        || surface.crop_height > 0x7fff
        || surface.output_width > 0x7fff
        || surface.output_height > 0x7fff
    {
        return Err(EncodeError::InvalidDimensions);
    }
    let pitch_units = surface.pitch_bytes >> PLANAR_PITCH_SHIFT;
    if surface.pitch_bytes & 0x3f != 0 || pitch_units == 0 || pitch_units > PLANAR_PITCH_MAX {
        return Err(EncodeError::InvalidPitch);
    }
    if surface.pitch_bytes < (surface.width as u32) * 4 {
        return Err(EncodeError::InvalidPitch);
    }
    Ok(())
}

fn put(out: &mut [u32], cursor: &mut usize, method: u32, value: u32) -> Result<(), EncodeError> {
    let pair = out
        .get_mut(*cursor..*cursor + 2)
        .ok_or(EncodeError::BufferTooSmall)?;
    pair[0] = method_header(method);
    pair[1] = value;
    *cursor += 2;
    Ok(())
}

/// Encodes an Ampere/C6+ NvDisplay Window flip using context-DMA plus `address >> 8`.
///
/// This function intentionally names the supported generation narrowly: the pitch-storage
/// payload differs on older C3/C5 classes. The C6+ value is [A]-corroborated by the oracle.
pub fn encode_window_flip_pre_blackwell(
    out: &mut [u32],
    surface: &XrgbSurface,
    context_dma_iso: u32,
    surface_address: u64,
) -> Result<usize, EncodeError> {
    const WORDS: usize = 20;
    validate(surface, out.len(), WORDS)?;
    if surface_address & 0xff != 0 || surface_address >> 40 != 0 {
        return Err(EncodeError::InvalidAddress);
    }
    let pitch_units = surface.pitch_bytes >> PLANAR_PITCH_SHIFT;
    let mut n = 0;
    put(out, &mut n, WIN_SET_CONTROL, surface.control)?;
    put(
        out,
        &mut n,
        WIN_SET_SIZE,
        ((surface.height as u32) << 16) | surface.width as u32,
    )?;
    put(
        out,
        &mut n,
        WIN_SET_CROPPED_SIZE_IN,
        ((surface.crop_height as u32) << 16) | surface.crop_width as u32,
    )?;
    put(
        out,
        &mut n,
        WIN_SET_SIZE_OUT,
        ((surface.output_height as u32) << 16) | surface.output_width as u32,
    )?;
    put(out, &mut n, WIN_SET_STORAGE, PITCH_STORAGE_C6_PLUS)?;
    put(out, &mut n, WIN_SET_PARAMS, XRGB8888_NV_FORMAT)?;
    put(out, &mut n, WIN_SET_PLANAR_STORAGE_0, pitch_units)?;
    put(out, &mut n, WIN_SET_CTX_DMA_ISO_0, context_dma_iso)?;
    put(
        out,
        &mut n,
        WIN_SET_OFFSET_ISO_0,
        (surface_address >> 8) as u32,
    )?;
    put(out, &mut n, NVC67E_UPDATE, surface.update_flags)?;
    Ok(n)
}

/// Encodes a Blackwell CA7E Window flip using a resolved 64-bit display address.
///
/// `aperture` takes the pre-shifted `CA7E_APERTURE_*` values. For coherent system
/// memory on a discrete GPU, use `CA7E_APERTURE_PHYSICAL_PCI_COHERENT` with an
/// address resolved for that target. The caller owns mapping and residency.
pub fn encode_window_flip_blackwell(
    out: &mut [u32],
    surface: &XrgbSurface,
    surface_address: u64,
    aperture: u32,
) -> Result<usize, EncodeError> {
    encode_ca_window(out, surface, surface_address, aperture, None)
}

pub(super) fn encode_ca_window(
    out: &mut [u32],
    surface: &XrgbSurface,
    surface_address: u64,
    aperture: u32,
    block: Option<BlockLinear>,
) -> Result<usize, EncodeError> {
    const WORDS: usize = 20;
    validate(surface, out.len(), WORDS)?;
    if surface_address == 0 || surface_address & 0xf != 0 {
        return Err(EncodeError::InvalidAddress);
    }
    if !matches!(
        aperture,
        CA7E_APERTURE_IOVA
            | CA7E_APERTURE_PHYSICAL_NVM
            | CA7E_APERTURE_PHYSICAL_PCI
            | CA7E_APERTURE_PHYSICAL_PCI_COHERENT
    ) {
        return Err(EncodeError::InvalidAperture);
    }
    // source: clca7e.h:127–133,172–173; nvkms-evo3.c:3894–3941.
    let (storage, pitch_units, kind) = match block {
        Some(block)
            if block.log2_gob_height
                <= NVCA7E_SET_STORAGE_BLOCK_HEIGHT_NVD_BLOCK_HEIGHT_THIRTYTWO_GOBS
                && (1..=PLANAR_PITCH_MAX).contains(&u32::from(block.pitch_blocks)) =>
        {
            (
                u32::from(block.log2_gob_height),
                u32::from(block.pitch_blocks),
                NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_KIND_BLOCKLINEAR << 1,
            )
        }
        Some(_) => return Err(EncodeError::InvalidPitch),
        None => (
            PITCH_STORAGE_C6_PLUS,
            surface.pitch_bytes >> PLANAR_PITCH_SHIFT,
            0,
        ),
    };
    let mut n = 0;
    put(out, &mut n, WIN_SET_CONTROL, surface.control)?;
    put(
        out,
        &mut n,
        WIN_SET_SIZE,
        ((surface.height as u32) << 16) | surface.width as u32,
    )?;
    put(
        out,
        &mut n,
        WIN_SET_CROPPED_SIZE_IN,
        ((surface.crop_height as u32) << 16) | surface.crop_width as u32,
    )?;
    put(
        out,
        &mut n,
        WIN_SET_SIZE_OUT,
        ((surface.output_height as u32) << 16) | surface.output_width as u32,
    )?;
    put(out, &mut n, WIN_SET_STORAGE, storage)?;
    put(out, &mut n, WIN_SET_PARAMS, XRGB8888_NV_FORMAT)?;
    put(out, &mut n, WIN_SET_PLANAR_STORAGE_0, pitch_units)?;
    put(
        out,
        &mut n,
        CA7E_SET_SURFACE_ADDR_HI_ISO_0,
        (surface_address >> 32) as u32,
    )?;
    put(
        out,
        &mut n,
        CA7E_SET_SURFACE_ADDR_LO_ISO_0,
        (surface_address as u32 & CA7E_ADDR_LO_MASK) | aperture | kind | CA7E_ADDR_PITCH_ENABLED,
    )?;
    put(out, &mut n, NVCA7E_UPDATE, surface.update_flags)?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> XrgbSurface {
        XrgbSurface {
            width: 1920,
            height: 1080,
            crop_width: 1920,
            crop_height: 1080,
            output_width: 1920,
            output_height: 1080,
            pitch_bytes: 7680,
            control: 0,
            update_flags: 1,
        }
    }

    fn hdr(method: u32) -> u32 {
        (1 << 18) | (method & 0xfffc)
    }

    #[test]
    fn put_and_encode_fail_closed_on_short_buffer() {
        // [V] A one-word buffer rejects the pair without advancing the cursor.
        let mut out = [0u32; 1];
        let mut cursor = 0usize;
        assert_eq!(
            put(&mut out, &mut cursor, 0x0308, 1),
            Err(EncodeError::BufferTooSmall)
        );
        assert_eq!(cursor, 0);
        let mut short = [0u32; 19];
        assert_eq!(
            encode_window_flip_pre_blackwell(&mut short, &sample(), 0xbeef_0001, 0x2_1234_5600),
            Err(EncodeError::BufferTooSmall)
        );
    }

    #[test]
    fn ampere_packet_matches_oracle_method_order() {
        let mut out = [0; 20];
        let n = encode_window_flip_pre_blackwell(&mut out, &sample(), 0xbeef_0001, 0x2_1234_5600)
            .unwrap();
        assert_eq!(n, 20);
        assert_eq!(
            out,
            [
                hdr(0x0308),
                0,
                hdr(0x0224),
                0x0438_0780,
                hdr(0x0298),
                0x0438_0780,
                hdr(0x02a4),
                0x0438_0780,
                hdr(0x0228),
                0,
                hdr(0x022c),
                0xe6,
                hdr(0x0230),
                120,
                hdr(0x0240),
                0xbeef_0001,
                hdr(0x0260),
                0x0212_3456,
                hdr(0x0200),
                1,
            ]
        );
    }

    #[test]
    fn blackwell_packet_matches_ca7e_surface_fields() {
        let mut out = [0; 20];
        let n = encode_window_flip_blackwell(
            &mut out,
            &sample(),
            0x2_1234_5600,
            CA7E_APERTURE_PHYSICAL_NVM,
        )
        .unwrap();
        assert_eq!(n, 20);
        assert_eq!(
            out,
            [
                hdr(0x0308),
                0,
                hdr(0x0224),
                0x0438_0780,
                hdr(0x0298),
                0x0438_0780,
                hdr(0x02a4),
                0x0438_0780,
                hdr(0x0228),
                0,
                hdr(0x022c),
                0xe6,
                hdr(0x0230),
                120,
                hdr(0x0658),
                2,
                hdr(0x0670),
                0x1234_5605,
                hdr(0x0200),
                1,
            ]
        );
    }

    #[test]
    fn blackwell_encodes_all_four_ca7e_apertures() {
        let mut out = [0; 20];
        for (aperture, expected_low) in [
            (CA7E_APERTURE_IOVA, 0x89ab_cdf1),
            (CA7E_APERTURE_PHYSICAL_NVM, 0x89ab_cdf5),
            (CA7E_APERTURE_PHYSICAL_PCI, 0x89ab_cdf9),
            (CA7E_APERTURE_PHYSICAL_PCI_COHERENT, 0x89ab_cdfd),
        ] {
            encode_window_flip_blackwell(&mut out, &sample(), 0xfedc_ba98_89ab_cdf0, aperture)
                .unwrap();
            // The low dword carries address bits 31:4, target 3:2 and enable 0.
            assert_eq!(
                &out[14..18],
                &[hdr(0x0658), 0xfedc_ba98, hdr(0x0670), expected_low]
            );
        }
    }

    #[test]
    fn errors_are_bounds_checked_and_do_not_write() {
        let mut tiny = [0xdead_beef; 19];
        assert_eq!(
            encode_window_flip_pre_blackwell(&mut tiny, &sample(), 1, 0x100),
            Err(EncodeError::BufferTooSmall)
        );
        assert!(tiny.iter().all(|x| *x == 0xdead_beef));
        let mut out = [0xdead_beef; 20];
        for aperture in [1, 2, 3, 5, 6, 7, 9, 10, 11, 13, 14, 15, 0x10, 0x8000_000c] {
            assert_eq!(
                encode_window_flip_blackwell(&mut out, &sample(), 0x100, aperture),
                Err(EncodeError::InvalidAperture)
            );
            assert_eq!(out, [0xdead_beef; 20]);
        }
        assert_eq!(
            encode_window_flip_pre_blackwell(&mut out, &sample(), 1, 0x101),
            Err(EncodeError::InvalidAddress)
        );
    }
}
