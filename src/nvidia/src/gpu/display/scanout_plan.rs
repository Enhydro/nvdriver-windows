#![forbid(unsafe_code)]

//! Offline composition of one EVO Core modeset and one Window update.

use super::{evo_core, evo_window};

/// Selects the encoder and how the caller's scanout address is interpreted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanoutArch {
    Ampere {
        context_dma_iso: u32,
        /// Base of the ISO context DMA in the same address space as `gpu_va`.
        context_dma_base: u64,
    },
    Blackwell {
        /// Pre-shifted CA7E target bits. See the `evo_window::CA7E_APERTURE_*` constants.
        aperture: u32,
    },
}

/// Raster timing and caller-validated route, control and update payloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeTiming {
    pub core: evo_core::CoreModeset,
    pub window_control: u32,
    pub window_update_flags: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceFormat {
    Xrgb8888,
    Xrgb8888BlockLinear(evo_window::BlockLinear),
    Other(u32),
}

/// A surface whose address and layout the caller has resolved for display access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceDesc {
    /// The display-accessible address, in the address space selected by `arch`.
    pub gpu_va: u64,
    /// Byte row stride for pitch-linear surfaces, or the logical row stride for block-linear.
    pub pitch_bytes: u32,
    pub width: u16,
    pub height: u16,
    pub format: SurfaceFormat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanoutPlan {
    pub core_dwords: usize,
    pub window_dwords: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanoutPlanError {
    GenerationMismatch,
    UnsupportedFormat,
    InvalidDimensions,
    InvalidAddress,
    InvalidContextDma,
    CoreBufferTooSmall,
    WindowBufferTooSmall,
    CoreEncode(evo_core::EncodeError),
    WindowEncode(evo_window::EncodeError),
}

// source: evo_core.rs:encode_core_modeset maximum emitted packet length
pub(super) const MAX_CORE_DWORDS: usize = 44;
// source: evo_window.rs:encode_window_flip_pre_blackwell, encode_window_flip_blackwell
pub(super) const MAX_WINDOW_DWORDS: usize = 20;

/// Encode Core first and Window second. On error both caller buffers stay intact.
///
/// Each returned count identifies the written prefix of the corresponding buffer.
/// Hardware ordering, allocation bounds and address mapping belong to the caller.
pub fn plan_scanout(
    arch: ScanoutArch,
    mode: &ModeTiming,
    surface: &SurfaceDesc,
    out_core: &mut [u32],
    out_window: &mut [u32],
) -> Result<ScanoutPlan, ScanoutPlanError> {
    let generation = match arch {
        ScanoutArch::Ampere { .. } => evo_core::Generation::Ampere,
        ScanoutArch::Blackwell { .. } => evo_core::Generation::Blackwell,
    };
    if mode.core.generation != generation {
        return Err(ScanoutPlanError::GenerationMismatch);
    }
    let timing = mode.core.timing;
    if surface.width == 0
        || surface.height == 0
        || surface.width != timing.active_width
        || surface.height != timing.active_height
        || timing.total_width < timing.active_width
        || timing.total_height < timing.active_height
    {
        return Err(ScanoutPlanError::InvalidDimensions);
    }
    if surface.gpu_va == 0 {
        return Err(ScanoutPlanError::InvalidAddress);
    }

    let mut core = [0; MAX_CORE_DWORDS];
    let mut window_words = [0; MAX_WINDOW_DWORDS];
    let core_dwords = evo_core::encode_core_modeset(&mut core, &mode.core)
        .map_err(ScanoutPlanError::CoreEncode)?;
    let window_dwords = plan_window(arch, mode, surface, &mut window_words)?;

    let core = core
        .get(..core_dwords)
        .ok_or(ScanoutPlanError::CoreBufferTooSmall)?;
    let window = window_words
        .get(..window_dwords)
        .ok_or(ScanoutPlanError::WindowBufferTooSmall)?;
    let core_out = out_core
        .get_mut(..core_dwords)
        .ok_or(ScanoutPlanError::CoreBufferTooSmall)?;
    let window_out = out_window
        .get_mut(..window_dwords)
        .ok_or(ScanoutPlanError::WindowBufferTooSmall)?;
    for (dst, src) in core_out.iter_mut().zip(core.iter()) {
        *dst = *src;
    }
    for (dst, src) in window_out.iter_mut().zip(window.iter()) {
        *dst = *src;
    }
    Ok(ScanoutPlan {
        core_dwords,
        window_dwords,
    })
}

pub(super) fn plan_window(
    arch: ScanoutArch,
    mode: &ModeTiming,
    surface: &SurfaceDesc,
    output: &mut [u32],
) -> Result<usize, ScanoutPlanError> {
    let timing = mode.core.timing;
    let generation = match arch {
        ScanoutArch::Ampere { .. } => evo_core::Generation::Ampere,
        ScanoutArch::Blackwell { .. } => evo_core::Generation::Blackwell,
    };
    if generation != mode.core.generation {
        return Err(ScanoutPlanError::GenerationMismatch);
    }
    if surface.width != timing.active_width || surface.height != timing.active_height {
        return Err(ScanoutPlanError::InvalidDimensions);
    }
    if surface.gpu_va == 0 {
        return Err(ScanoutPlanError::InvalidAddress);
    }
    let block = match surface.format {
        SurfaceFormat::Xrgb8888 => None,
        SurfaceFormat::Xrgb8888BlockLinear(block)
            if generation == evo_core::Generation::Blackwell =>
        {
            Some(block)
        }
        _ => return Err(ScanoutPlanError::UnsupportedFormat),
    };
    let window = evo_window::XrgbSurface {
        width: surface.width,
        height: surface.height,
        crop_width: surface.width,
        crop_height: surface.height,
        output_width: timing.active_width,
        output_height: timing.active_height,
        pitch_bytes: surface.pitch_bytes,
        control: mode.window_control,
        update_flags: mode.window_update_flags,
    };
    match arch {
        ScanoutArch::Ampere {
            context_dma_iso,
            context_dma_base,
        } => {
            if context_dma_iso == 0 {
                return Err(ScanoutPlanError::InvalidContextDma);
            }
            let offset = surface
                .gpu_va
                .checked_sub(context_dma_base)
                .ok_or(ScanoutPlanError::InvalidAddress)?;
            evo_window::encode_window_flip_pre_blackwell(output, &window, context_dma_iso, offset)
        }
        ScanoutArch::Blackwell { aperture } => {
            evo_window::encode_ca_window(output, &window, surface.gpu_va, aperture, block)
        }
    }
    .map_err(ScanoutPlanError::WindowEncode)
}

#[cfg(test)]
mod tests {
    use super::*;
    use evo_core::{CoreModeset, Generation, RasterTiming};

    // source: evo_window.rs:ampere_packet_matches_oracle_method_order
    const AMPERE: ScanoutArch = ScanoutArch::Ampere {
        context_dma_iso: 0xbeef_0001,
        context_dma_base: 0x1000_0000,
    };
    // source: clca7e.h:NVCA7E_SET_SURFACE_ADDRESS_LO_ISO_TARGET_PHYSICAL_PCI_COHERENT
    const BLACKWELL: ScanoutArch = ScanoutArch::Blackwell {
        aperture: evo_window::CA7E_APERTURE_PHYSICAL_PCI_COHERENT,
    };

    fn mode(generation: Generation) -> ModeTiming {
        ModeTiming {
            core: CoreModeset {
                generation,
                // Route and control values from the existing Core golden tests.
                head: 1,
                sor: 2,
                sor_protocol: 8,
                display_id: 4,
                window: 2,
                window_format_usage_bounds: u32::MAX,
                window_usage_bounds: 0x0012_0000,
                control_or: 0x41,
                head_control: 0,
                output_scaler: 0x11,
                output_adjust_x: 0,
                output_adjust_y: 0,
                update_flags: 1,
                timing: RasterTiming {
                    active_width: 1920,
                    active_height: 1080,
                    total_width: 2200,
                    total_height: 1125,
                    h_sync_end: 43,
                    v_sync_end: 4,
                    h_blank_end: 191,
                    v_blank_end: 40,
                    h_blank_start: 2111,
                    v_blank_start: 1120,
                    pixel_clock_khz: 148_500,
                },
            },
            window_control: 0,
            window_update_flags: 1,
        }
    }

    fn surface() -> SurfaceDesc {
        SurfaceDesc {
            gpu_va: 0x2_1234_5600,
            pitch_bytes: 7680,
            width: 1920,
            height: 1080,
            format: SurfaceFormat::Xrgb8888,
        }
    }

    fn assert_packet(words: &[u32], expected: &[(u32, u32)]) {
        assert_eq!(words.len(), expected.len() * 2);
        for (pair, &(method, value)) in words.as_chunks::<2>().0.iter().zip(expected) {
            // Method header for a single payload dword, as in both encoder goldens.
            assert_eq!(pair, &[(1 << 18) | method, value]);
        }
    }

    fn golden(arch: ScanoutArch, generation: Generation) {
        let mut surf = surface();
        if let ScanoutArch::Ampere {
            context_dma_base, ..
        } = arch
        {
            // Preserve the original golden OFFSET while exercising nonzero DMA base subtraction.
            surf.gpu_va += context_dma_base;
        }
        let mut core = [u32::MAX; 47];
        let mut window = [u32::MAX; 21];
        let plan = plan_scanout(arch, &mode(generation), &surf, &mut core, &mut window).unwrap();
        let (head_base, core_count) = match generation {
            Generation::Ampere => (0x2400, 40),
            Generation::Blackwell => (0x2800, 44),
        };
        assert_eq!(
            plan,
            ScanoutPlan {
                core_dwords: core_count,
                window_dwords: 20
            }
        );
        // Existing Core golden method order, with 1080p60 coordinates. Raster pairs are
        // (y << 16) | x, e.g. totals 1125:2200 = 0x0465_0898. Pixel clock is 148.5 MHz.
        assert_packet(
            &core[..22],
            &[
                (0x340, 0x802),
                (0x1100, 1),
                (0x1104, u32::MAX),
                (0x1110, 0x120000),
                (head_base + 0x20, 4),
                (head_base + 0x04, 0x41),
                (head_base + 0x08, 0),
                (head_base + 0x64, 0x0465_0898),
                (head_base + 0x68, 0x0004_002b),
                (head_base + 0x6c, 0x0028_00bf),
                (head_base + 0x70, 0x0460_083f),
            ],
        );
        let tail = match generation {
            Generation::Ampere => {
                assert_packet(
                    &core[22..28],
                    &[(0x240c, 148_500_000), (0x241c, 0), (0x2428, 148_500_000)],
                );
                28
            }
            Generation::Blackwell => {
                assert_packet(
                    &core[22..32],
                    &[
                        (0x280c, 148_500_000),
                        (0x28c0, 0),
                        (0x281c, 0),
                        (0x2828, 148_500_000),
                        (0x28c4, 0),
                    ],
                );
                32
            }
        };
        assert_packet(
            &core[tail..plan.core_dwords],
            &[
                (head_base + 0x14, 0x11),
                (head_base + 0x48, 0),
                (head_base + 0x4c, 0x0438_0780),
                (head_base + 0x58, 0x0438_0780),
                (head_base + 0x5c, 0),
                (0x200, 1),
            ],
        );
        let address_methods = match generation {
            Generation::Ampere => [(0x0240, 0xbeef_0001), (0x0260, 0x0212_3456)],
            Generation::Blackwell => [(0x0658, 2), (0x0670, 0x1234_560d)],
        };
        // The Blackwell low address dword combines the address, coherent PCI target and enable.
        assert_packet(
            &window[..plan.window_dwords],
            &[
                (0x0308, 0),
                (0x0224, 0x0438_0780),
                (0x0298, 0x0438_0780),
                (0x02a4, 0x0438_0780),
                (0x0228, 0),
                (0x022c, 0xe6),
                (0x0230, 120),
                address_methods[0],
                address_methods[1],
                (0x0200, 1),
            ],
        );
        assert!(core[plan.core_dwords..]
            .iter()
            .all(|&word| word == u32::MAX));
        assert_eq!(window[plan.window_dwords], u32::MAX);
    }

    #[test]
    fn short_output_buffers_fail_closed_without_touching_them() {
        // [V] Undersized caller buffers are rejected before any dword is copied.
        let mode = mode(Generation::Ampere);
        let mut surf = surface();
        surf.gpu_va += 0x1000_0000;
        let mut core = [u32::MAX; 39];
        let mut window = [u32::MAX; 21];
        assert_eq!(
            plan_scanout(AMPERE, &mode, &surf, &mut core, &mut window),
            Err(ScanoutPlanError::CoreBufferTooSmall)
        );
        assert!(core.iter().all(|&word| word == u32::MAX));
        let mut core = [u32::MAX; 47];
        let mut window = [u32::MAX; 19];
        assert_eq!(
            plan_scanout(AMPERE, &mode, &surf, &mut core, &mut window),
            Err(ScanoutPlanError::WindowBufferTooSmall)
        );
        assert!(window.iter().all(|&word| word == u32::MAX));
    }

    #[test]
    fn ampere_1080p_matches_core_and_window_goldens() {
        golden(AMPERE, Generation::Ampere);
    }

    #[test]
    fn blackwell_1080p_matches_core_and_window_goldens() {
        golden(BLACKWELL, Generation::Blackwell);
    }

    fn fails(
        arch: ScanoutArch,
        mode: ModeTiming,
        surface: SurfaceDesc,
        capacity: (usize, usize),
        error: ScanoutPlanError,
    ) {
        let mut core = [0xdead_beef; 46];
        let mut window = [0xdead_beef; 20];
        assert_eq!(
            plan_scanout(
                arch,
                &mode,
                &surface,
                &mut core[..capacity.0],
                &mut window[..capacity.1]
            ),
            Err(error),
        );
        assert!(core
            .into_iter()
            .chain(window)
            .all(|word| word == 0xdead_beef));
    }

    #[test]
    fn rejects_invalid_plans_without_touching_either_buffer() {
        use ScanoutPlanError::*;
        let a = mode(Generation::Ampere);
        let b = mode(Generation::Blackwell);
        let s = surface();
        let full = (46, 20);
        fails(AMPERE, b, s, full, GenerationMismatch);
        fails(
            AMPERE,
            a,
            SurfaceDesc {
                format: SurfaceFormat::Other(0),
                ..s
            },
            full,
            UnsupportedFormat,
        );
        for invalid in [
            SurfaceDesc { width: 0, ..s },
            SurfaceDesc { height: 1079, ..s },
        ] {
            fails(AMPERE, a, invalid, full, InvalidDimensions);
        }
        let mut invalid_mode = a;
        invalid_mode.core.timing.total_width = 1919;
        fails(AMPERE, invalid_mode, s, full, InvalidDimensions);
        fails(
            AMPERE,
            a,
            SurfaceDesc { gpu_va: 0, ..s },
            full,
            InvalidAddress,
        );
        fails(
            AMPERE,
            a,
            SurfaceDesc { gpu_va: 0x100, ..s },
            full,
            InvalidAddress,
        );
        fails(
            ScanoutArch::Ampere {
                context_dma_iso: 0,
                context_dma_base: 0,
            },
            a,
            s,
            full,
            InvalidContextDma,
        );
        fails(AMPERE, a, s, (39, 20), CoreBufferTooSmall);
        fails(BLACKWELL, b, s, (43, 20), CoreBufferTooSmall);
        fails(AMPERE, a, s, (42, 19), WindowBufferTooSmall);

        invalid_mode = a;
        invalid_mode.core.timing.pixel_clock_khz = 0;
        fails(
            AMPERE,
            invalid_mode,
            s,
            full,
            CoreEncode(evo_core::EncodeError::InvalidTiming),
        );
        invalid_mode.core.timing.pixel_clock_khz = 2_400_000;
        fails(
            AMPERE,
            invalid_mode,
            s,
            full,
            CoreEncode(evo_core::EncodeError::InvalidPixelClock),
        );
        for (core, error) in [
            (
                CoreModeset { head: 8, ..a.core },
                evo_core::EncodeError::InvalidHead,
            ),
            (
                CoreModeset {
                    window: 32,
                    ..a.core
                },
                evo_core::EncodeError::InvalidWindow,
            ),
            (
                CoreModeset {
                    sor_protocol: 3,
                    ..a.core
                },
                evo_core::EncodeError::InvalidProtocol,
            ),
            (
                CoreModeset {
                    output_scaler: 0,
                    ..a.core
                },
                evo_core::EncodeError::InvalidScaler,
            ),
        ] {
            fails(AMPERE, ModeTiming { core, ..a }, s, full, CoreEncode(error));
        }
        for pitch_bytes in [0, 7679, 7616, 0x80000] {
            fails(
                AMPERE,
                a,
                SurfaceDesc { pitch_bytes, ..s },
                full,
                WindowEncode(evo_window::EncodeError::InvalidPitch),
            );
        }
        for (arch, mode, gpu_va) in [
            (AMPERE, a, s.gpu_va + 16),
            (AMPERE, a, 1 << 41),
            (BLACKWELL, b, s.gpu_va + 1),
        ] {
            fails(
                arch,
                mode,
                SurfaceDesc { gpu_va, ..s },
                full,
                WindowEncode(evo_window::EncodeError::InvalidAddress),
            );
        }
        fails(
            ScanoutArch::Blackwell { aperture: 0x10 },
            b,
            s,
            full,
            WindowEncode(evo_window::EncodeError::InvalidAperture),
        );
    }

    #[test]
    fn permits_zero_offset_inside_nonzero_context_dma_base() {
        let mut c = [0; 42];
        let mut w = [0; 20];
        let s = surface();
        let arch = ScanoutArch::Ampere {
            context_dma_iso: 1,
            context_dma_base: s.gpu_va,
        };
        assert!(plan_scanout(arch, &mode(Generation::Ampere), &s, &mut c, &mut w).is_ok());
        assert_packet(&w[16..18], &[(0x0260, 0)]);
    }
}

#[cfg(test)]
mod boundary_tests {
    use super::*;

    // source: clca7e.h:863–875 (pre-shifted target bits 3:2), nvkms-evo4.c
    const DMA_ISO: u32 = 0xbeef_0001;
    const DMA_BASE: u64 = 0x1000_0000;
    const SURFACE_VA: u64 = 0x2_1234_5600;
    const SURFACE_OFFSET: u64 = SURFACE_VA - DMA_BASE;
    const APERTURE: u32 = evo_window::CA7E_APERTURE_PHYSICAL_PCI_COHERENT;

    const AMPERE_ARCH: ScanoutArch = ScanoutArch::Ampere {
        context_dma_iso: DMA_ISO,
        context_dma_base: DMA_BASE,
    };
    const BLACKWELL_ARCH: ScanoutArch = ScanoutArch::Blackwell { aperture: APERTURE };

    fn base_mode(generation: evo_core::Generation) -> ModeTiming {
        ModeTiming {
            core: evo_core::CoreModeset {
                generation,
                head: 1,
                sor: 2,
                sor_protocol: 8,
                display_id: 4,
                window: 2,
                window_format_usage_bounds: u32::MAX,
                window_usage_bounds: 0x0012_0000,
                control_or: 0x41,
                head_control: 0,
                output_scaler: 0x11,
                output_adjust_x: 0,
                output_adjust_y: 0,
                update_flags: 1,
                timing: evo_core::RasterTiming {
                    active_width: 1920,
                    active_height: 1080,
                    total_width: 2200,
                    total_height: 1125,
                    h_sync_end: 43,
                    v_sync_end: 4,
                    h_blank_end: 191,
                    v_blank_end: 40,
                    h_blank_start: 2111,
                    v_blank_start: 1120,
                    pixel_clock_khz: 148_500,
                },
            },
            window_control: 0,
            window_update_flags: 1,
        }
    }

    fn base_surface() -> SurfaceDesc {
        SurfaceDesc {
            gpu_va: SURFACE_VA,
            pitch_bytes: 7680,
            width: 1920,
            height: 1080,
            format: SurfaceFormat::Xrgb8888,
        }
    }

    fn window_surface(mode: &ModeTiming, surface: &SurfaceDesc) -> evo_window::XrgbSurface {
        let t = mode.core.timing;
        evo_window::XrgbSurface {
            width: surface.width,
            height: surface.height,
            crop_width: surface.width,
            crop_height: surface.height,
            output_width: t.active_width,
            output_height: t.active_height,
            pitch_bytes: surface.pitch_bytes,
            control: mode.window_control,
            update_flags: mode.window_update_flags,
        }
    }

    fn method_value(words: &[u32], method: u32) -> Option<u32> {
        let pairs = words.as_chunks::<2>().0;
        for pair in pairs {
            let [hdr, val] = *pair;
            if hdr & 0x3ffc == method & 0x3ffc {
                return Some(val);
            }
        }
        None
    }

    fn assert_plan_err(
        arch: ScanoutArch,
        mode: &ModeTiming,
        surface: &SurfaceDesc,
        core_cap: usize,
        win_cap: usize,
        expected: ScanoutPlanError,
    ) {
        let mut core = [0xdead_beefu32; 48];
        let mut win = [0xcafebabeu32; 24];
        let result = plan_scanout(
            arch,
            mode,
            surface,
            &mut core[..core_cap],
            &mut win[..win_cap],
        );
        assert_eq!(result, Err(expected));
        assert!(core.iter().all(|&w| w == 0xdead_beef));
        assert!(win.iter().all(|&w| w == 0xcafebabe));
    }

    #[test]
    fn boundary_sweep_matches_direct_encoders_and_preserves_tails() {
        // [A] Open class headers: clc67d.h:59-66 (method count bit 18,
        // offset 13:2), clca7d.h:59-66 (offset 15:2), clc67e.h/clca7e.h
        // window packet. [V] Verify every head/window/SOR boundary pair
        // through the planner against the direct encoders and pin tails.
        assert_eq!(MAX_CORE_DWORDS, 44);
        assert_eq!(MAX_WINDOW_DWORDS, 20);
        for (generation, arch) in [
            (evo_core::Generation::Ampere, AMPERE_ARCH),
            (evo_core::Generation::Blackwell, BLACKWELL_ARCH),
        ] {
            let is_blackwell = generation == evo_core::Generation::Blackwell;
            for head in 0..8u8 {
                for window in 0..32u8 {
                    for sor in [0u8, 1, 7, 15, 255] {
                        let mut mode = base_mode(generation);
                        mode.core.head = head;
                        mode.core.window = window;
                        mode.core.sor = sor;
                        let surface = base_surface();
                        let mut core = [0xdead_beefu32; 48];
                        let mut win = [0xcafebabeu32; 24];
                        let plan = match plan_scanout(arch, &mode, &surface, &mut core, &mut win) {
                            Ok(p) => p,
                            Err(e) => panic!("unexpected planner error {e:?}"),
                        };
                        assert_eq!(plan.core_dwords, if is_blackwell { 44 } else { 40 });
                        assert_eq!(plan.window_dwords, 20);

                        let mut direct_core = [0u32; MAX_CORE_DWORDS];
                        let core_n =
                            match evo_core::encode_core_modeset(&mut direct_core, &mode.core) {
                                Ok(n) => n,
                                Err(e) => panic!("unexpected core error {e:?}"),
                            };
                        assert_eq!(core_n, plan.core_dwords);
                        assert_eq!(
                            core.get(..plan.core_dwords),
                            direct_core.get(..core_n),
                            "core head={head} window={window} sor={sor}"
                        );
                        assert!(core
                            .get(plan.core_dwords..)
                            .is_some_and(|tail| tail.iter().all(|&w| w == 0xdead_beef)));
                        assert!(win
                            .get(plan.window_dwords..)
                            .is_some_and(|tail| tail.iter().all(|&w| w == 0xcafebabe)));

                        let surf = window_surface(&mode, &surface);
                        let mut direct_win = [0u32; MAX_WINDOW_DWORDS];
                        let win_n = match arch {
                            ScanoutArch::Ampere { .. } => {
                                evo_window::encode_window_flip_pre_blackwell(
                                    &mut direct_win,
                                    &surf,
                                    DMA_ISO,
                                    SURFACE_OFFSET,
                                )
                            }
                            ScanoutArch::Blackwell { .. } => {
                                evo_window::encode_window_flip_blackwell(
                                    &mut direct_win,
                                    &surf,
                                    SURFACE_VA,
                                    APERTURE,
                                )
                            }
                        };
                        let win_n = match win_n {
                            Ok(n) => n,
                            Err(e) => panic!("unexpected window error {e:?}"),
                        };
                        assert_eq!(win_n, plan.window_dwords);
                        assert_eq!(
                            win.get(..plan.window_dwords),
                            direct_win.get(..win_n),
                            "window head={head} window={window}"
                        );

                        // Deterministic replay with fresh sentinel buffers.
                        let mut core2 = [0xdead_beefu32; 48];
                        let mut win2 = [0xcafebabeu32; 24];
                        let plan2 = match plan_scanout(arch, &mode, &surface, &mut core2, &mut win2)
                        {
                            Ok(p) => p,
                            Err(e) => panic!("unexpected replay error {e:?}"),
                        };
                        assert_eq!(plan2, plan);
                        assert_eq!(core2, core);
                        assert_eq!(win2, win);
                    }
                }
            }
        }
    }

    #[test]
    fn exact_address_boundaries_and_blackwell_alignment() {
        // [A] clc67e.h:181 SET_OFFSET(0) uses address >> 8 with 256 B
        // alignment; clca7e.h:863-875 CA7E low keeps bits 31:4, target
        // bits 3:2, kind bit 1 (pitch=0) and enable bit 0.
        let mode_a = base_mode(evo_core::Generation::Ampere);
        let max_offset = (1u64 << 40) - 0x100;
        let mut core = [0u32; 48];
        let mut win = [0u32; 24];
        let ok_surface = SurfaceDesc {
            gpu_va: DMA_BASE + max_offset,
            ..base_surface()
        };
        match plan_scanout(AMPERE_ARCH, &mode_a, &ok_surface, &mut core, &mut win) {
            Ok(p) => assert_eq!(p.window_dwords, 20),
            Err(e) => panic!("max aligned offset rejected: {e:?}"),
        }
        assert_eq!(method_value(&win, 0x0260), Some((max_offset >> 8) as u32));
        // 2^40 offset, misaligned offset, and base-1 / zero address reject.
        for (va, expected) in [
            (
                DMA_BASE + (1u64 << 40),
                ScanoutPlanError::WindowEncode(evo_window::EncodeError::InvalidAddress),
            ),
            (
                DMA_BASE + 0x101,
                ScanoutPlanError::WindowEncode(evo_window::EncodeError::InvalidAddress),
            ),
            (DMA_BASE - 1, ScanoutPlanError::InvalidAddress),
            (0, ScanoutPlanError::InvalidAddress),
        ] {
            let surface = SurfaceDesc {
                gpu_va: va,
                ..base_surface()
            };
            assert_plan_err(AMPERE_ARCH, &mode_a, &surface, 48, 24, expected);
        }

        // Blackwell CA7E accepts a 16-byte aligned 64-bit address and
        // rejects zero or a low nibble in bits 3:0 before touching buffers.
        let mode_b = base_mode(evo_core::Generation::Blackwell);
        let max_va = 0xffff_ffff_ffff_fff0u64;
        let max_surface = SurfaceDesc {
            gpu_va: max_va,
            ..base_surface()
        };
        match plan_scanout(BLACKWELL_ARCH, &mode_b, &max_surface, &mut core, &mut win) {
            Ok(p) => assert_eq!(p.window_dwords, 20),
            Err(e) => panic!("max aligned Blackwell address rejected: {e:?}"),
        }
        assert_eq!(method_value(&win, 0x0658), Some(0xffff_ffff));
        assert_eq!(
            method_value(&win, 0x0670),
            Some((max_va as u32 & !0xf) | APERTURE | 1)
        );
        for (va, expected) in [
            (
                1u64,
                ScanoutPlanError::WindowEncode(evo_window::EncodeError::InvalidAddress),
            ),
            (
                8u64,
                ScanoutPlanError::WindowEncode(evo_window::EncodeError::InvalidAddress),
            ),
            (
                0xffff_ffff_ffff_fff1u64,
                ScanoutPlanError::WindowEncode(evo_window::EncodeError::InvalidAddress),
            ),
            (
                0xffff_ffff_ffff_fff8u64,
                ScanoutPlanError::WindowEncode(evo_window::EncodeError::InvalidAddress),
            ),
            (0, ScanoutPlanError::InvalidAddress),
        ] {
            let surface = SurfaceDesc {
                gpu_va: va,
                ..base_surface()
            };
            assert_plan_err(BLACKWELL_ARCH, &mode_b, &surface, 48, 24, expected);
        }
    }

    #[test]
    fn blackwell_block_linear_gob_pitch_boundaries_and_precedence() {
        // [A] clca7e.h:126-133: SET_STORAGE block height nibble 0..=5
        // (THIRTYTWO_GOBS=5); planar pitch field 13 bits 1..=0x1fff;
        // kind bit 1 selects block-linear (`clca7e.h:872-874`).
        let mode_b = base_mode(evo_core::Generation::Blackwell);
        let mut core = [0u32; 48];
        let mut win = [0u32; 24];
        for (gob, pitch) in [(0u8, 1u16), (5, 0x1fff)] {
            let surface = SurfaceDesc {
                format: SurfaceFormat::Xrgb8888BlockLinear(evo_window::BlockLinear {
                    log2_gob_height: gob,
                    pitch_blocks: pitch,
                }),
                ..base_surface()
            };
            match plan_scanout(BLACKWELL_ARCH, &mode_b, &surface, &mut core, &mut win) {
                Ok(p) => assert_eq!(p.window_dwords, 20),
                Err(e) => panic!("valid block-linear rejected: {e:?}"),
            }
            assert_eq!(method_value(&win, 0x0228), Some(u32::from(gob)));
            assert_eq!(method_value(&win, 0x0230), Some(u32::from(pitch)));
            let low = method_value(&win, 0x0670);
            let want_low = (SURFACE_VA as u32 & !0xf) | APERTURE | (1 << 1) | 1;
            assert_eq!(low, Some(want_low));
        }
        for (gob, pitch) in [(6u8, 1u16), (255, 1), (5, 0), (5, 0x2000)] {
            let surface = SurfaceDesc {
                format: SurfaceFormat::Xrgb8888BlockLinear(evo_window::BlockLinear {
                    log2_gob_height: gob,
                    pitch_blocks: pitch,
                }),
                ..base_surface()
            };
            assert_plan_err(
                BLACKWELL_ARCH,
                &mode_b,
                &surface,
                48,
                24,
                ScanoutPlanError::WindowEncode(evo_window::EncodeError::InvalidPitch),
            );
        }
        // Ampere rejects block-linear format before touching either buffer.
        let mode_a = base_mode(evo_core::Generation::Ampere);
        let block = SurfaceDesc {
            format: SurfaceFormat::Xrgb8888BlockLinear(evo_window::BlockLinear {
                log2_gob_height: 0,
                pitch_blocks: 1,
            }),
            ..base_surface()
        };
        assert_plan_err(
            AMPERE_ARCH,
            &mode_a,
            &block,
            48,
            24,
            ScanoutPlanError::UnsupportedFormat,
        );
        // Core encoding/validation errors precede window format checks.
        let mut bad_core = mode_a;
        bad_core.core.sor_protocol = 3;
        assert_plan_err(
            AMPERE_ARCH,
            &bad_core,
            &block,
            48,
            24,
            ScanoutPlanError::CoreEncode(evo_core::EncodeError::InvalidProtocol),
        );
        // ISO context DMA checked before subtracting a caller address.
        let no_iso = ScanoutArch::Ampere {
            context_dma_iso: 0,
            context_dma_base: DMA_BASE,
        };
        assert_plan_err(
            no_iso,
            &mode_a,
            &SurfaceDesc {
                gpu_va: DMA_BASE,
                ..base_surface()
            },
            48,
            24,
            ScanoutPlanError::InvalidContextDma,
        );
        // Capacity precedence: core is checked before window.
        assert_plan_err(
            AMPERE_ARCH,
            &mode_a,
            &base_surface(),
            39,
            19,
            ScanoutPlanError::CoreBufferTooSmall,
        );
        assert_plan_err(
            AMPERE_ARCH,
            &mode_a,
            &base_surface(),
            48,
            19,
            ScanoutPlanError::WindowBufferTooSmall,
        );
    }
}
