// ---------------------------------------------------------------------------
// evo_bringup sequencer: fault injection against a fake platform.
// Compact reimplementation of the in-crate test fake's contract:
// DMA storage by handle id, notifier records for caller-supplied
// handles 3/4, PUT/GET progression on ctrl reads, and a call-counted
// fault-injection point. The fake itself never panics on bad offsets.
// ---------------------------------------------------------------------------

use nv_win_abi::NvStatus;
use nv_win_core::gpu::display::evo_bringup::{
    Channel, Config, DmaBuf, EvoBringup, EvoPlatform, Family, Handles, IoError, Kind,
    NotifierAddress, NotifierSlot, RmError, State, ValidatedScanout, R570_CHANNEL_WIRE,
};
use nv_win_core::gpu::display::evo_core::{CoreModeset, Generation, RasterTiming};
use nv_win_core::gpu::display::scanout_plan::{
    ModeTiming, ScanoutArch, SurfaceDesc, SurfaceFormat,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FaultMode {
    #[default]
    Transport,
    RmStatus,
    AmbiguousTimeout,
}

#[derive(Default)]
struct FakePlatform {
    calls: usize,
    fail_at: Option<usize>,
    mode: FaultMode,
    stalls: bool,
    suppress_notifier: bool,
    wrong_notifier: bool,
    storage: Vec<Vec<u8>>,
    records: [[u32; 4]; 2],
    put: [u32; 2],
    get: [u32; 2],
    read_after_put: [bool; 2],
}

impl FakePlatform {
    fn record(&mut self) -> Result<(), IoError> {
        let at = self.calls;
        self.calls += 1;
        if self.fail_at == Some(at) {
            Err(IoError(0xf00d))
        } else {
            Ok(())
        }
    }
    fn rm(&mut self) -> Result<(), RmError> {
        self.record().map_err(|_| match self.mode {
            FaultMode::Transport => RmError {
                transport: Some(0xf00d),
                rm_status: None,
            },
            FaultMode::RmStatus => RmError {
                transport: None,
                rm_status: Some(NvStatus::INVALID_ARGUMENT),
            },
            FaultMode::AmbiguousTimeout => RmError {
                transport: None,
                rm_status: Some(NvStatus::TIMEOUT),
            },
        })
    }
    fn kind_index(kind: Kind) -> usize {
        match kind {
            Kind::Core => 0,
            Kind::Window => 1,
        }
    }
}

impl EvoPlatform for FakePlatform {
    type DmaHandle = u32;

    fn rm_alloc(
        &mut self,
        _c: u32,
        _p: u32,
        _h: u32,
        _k: u32,
        _params: &[u8],
    ) -> Result<(), RmError> {
        self.rm()
    }
    fn rm_control(
        &mut self,
        _c: u32,
        _o: u32,
        _cmd: u32,
        _params: &mut [u8],
    ) -> Result<(), RmError> {
        self.rm()
    }
    fn rm_free(&mut self, _c: u32, _p: u32, _h: u32) -> Result<(), RmError> {
        self.rm()
    }
    fn alloc_dma(&mut self, bytes: u32, _align: u32) -> Result<DmaBuf<u32>, IoError> {
        self.record()?;
        self.storage.push(vec![0u8; bytes as usize]);
        let id = self.storage.len() as u32; // 1-based; 0 unused
        Ok(DmaBuf {
            cpu: id,
            bus_addr: u64::from(id) * 0x1000,
            len: bytes,
        })
    }
    fn free_dma(&mut self, _buf: DmaBuf<u32>) {
        self.calls += 1;
    }
    fn write_dwords(&mut self, buf: DmaBuf<u32>, off: u32, words: &[u32]) -> Result<(), IoError> {
        self.record()?;
        if buf.cpu >= 3 && buf.cpu <= 4 {
            let rec = &mut self.records[(buf.cpu - 3) as usize];
            for (slot, word) in rec.iter_mut().zip(words.iter()) {
                *slot = *word;
            }
            return Ok(());
        }
        let storage = self
            .storage
            .get_mut(buf.cpu.checked_sub(1).ok_or(IoError(0xbad0))? as usize)
            .ok_or(IoError(0xbad0))?;
        let start = off as usize;
        let end = start + words.len() * 4;
        let dst = storage.get_mut(start..end).ok_or(IoError(0xbad1))?;
        for (i, word) in words.iter().enumerate() {
            dst[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        Ok(())
    }
    fn read_dwords(
        &mut self,
        buf: DmaBuf<u32>,
        off: u32,
        words: &mut [u32],
    ) -> Result<(), IoError> {
        self.record()?;
        if buf.cpu >= 3 && buf.cpu <= 4 {
            let rec = self.records[(buf.cpu - 3) as usize];
            for (slot, word) in words.iter_mut().zip(rec.iter()) {
                *slot = *word;
            }
            return Ok(());
        }
        let storage = self
            .storage
            .get(buf.cpu.checked_sub(1).ok_or(IoError(0xbad0))? as usize)
            .ok_or(IoError(0xbad0))?;
        let start = off as usize;
        for (i, word) in words.iter_mut().enumerate() {
            let at = start + i * 4;
            if let Some(raw) = storage.get(at..at + 4) {
                *word = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
            } else {
                *word = 0;
            }
        }
        Ok(())
    }
    fn read_ctrl_u32(&mut self, channel: Channel, off: u32) -> Result<u32, IoError> {
        self.record()?;
        let idx = Self::kind_index(channel.kind);
        let put = self.put[idx];
        if off == 0 {
            return Ok(put);
        }
        if off != 4 || put == 0 || self.stalls {
            return Ok(self.get[idx]);
        }
        if !self.read_after_put[idx] {
            self.read_after_put[idx] = true;
            return Ok(self.get[idx]);
        }
        self.get[idx] = put;
        if !self.suppress_notifier {
            self.records[idx] = [
                if self.wrong_notifier {
                    0xc000_0000
                } else {
                    0x8000_0002
                },
                0,
                10,
                2,
            ];
        }
        Ok(put)
    }
    fn write_ctrl_u32(&mut self, channel: Channel, off: u32, value: u32) -> Result<(), IoError> {
        self.record()?;
        if off == 0 {
            let idx = Self::kind_index(channel.kind);
            self.put[idx] = value;
            self.read_after_put[idx] = false;
        }
        Ok(())
    }
    fn wait_ms(&mut self, _millis: u32) -> Result<(), IoError> {
        self.record()
    }
}

fn bringup_config<'a>(
    family: Family,
    classes: &'a [u32],
    caps: &'a mut [u8],
    scratch: &'a mut [u8],
) -> Config<'a> {
    Config {
        family,
        supported_classes: classes,
        caps_params: caps,
        wire_scratch: scratch,
        handles: Handles {
            client: 1,
            device: 2,
            internal_client: 3,
            internal_subdevice: 4,
            common: 5,
            root: 6,
            core: 7,
            window: 8,
        },
        window_instance: 0,
        poll_budget: NonZeroU16::new(2).expect("nonzero budget"),
        verified_pushbuffer_retirement: true,
        wire: R570_CHANNEL_WIRE,
    }
}

fn scanout_request<'a>(
    mode: &'a ModeTiming,
    surface: &'a SurfaceDesc,
) -> ValidatedScanout<'a, u32> {
    ValidatedScanout {
        arch: ScanoutArch::Ampere {
            context_dma_iso: 0x103,
            context_dma_base: 0,
        },
        mode,
        surface,
        core_notifier: NotifierSlot {
            dma: DmaBuf {
                cpu: 3,
                bus_addr: 0x3000,
                len: 16,
            },
            address: NotifierAddress::BoundContextDma(0x101),
        },
        window_notifier: NotifierSlot {
            dma: DmaBuf {
                cpu: 4,
                bus_addr: 0x4000,
                len: 16,
            },
            address: NotifierAddress::BoundContextDma(0x102),
        },
    }
}

fn scanout_mode() -> (ModeTiming, SurfaceDesc) {
    let mode = ModeTiming {
        core: CoreModeset {
            generation: Generation::Ampere,
            head: 0,
            sor: 0,
            sor_protocol: 8,
            display_id: 1,
            window: 0,
            window_format_usage_bounds: 4,
            window_usage_bounds: 1920,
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
    };
    let surface = SurfaceDesc {
        gpu_va: 0x8000,
        pitch_bytes: (u32::from(mode.core.timing.active_width) * 4).next_multiple_of(64),
        width: mode.core.timing.active_width,
        height: mode.core.timing.active_height,
        format: SurfaceFormat::Xrgb8888,
    };
    (mode, surface)
}

#[test]
fn evo_bringup_happy_path_reaches_complete() {
    let classes = [0x73, 0xc670, 0xc67d, 0xc67e];
    let mut caps = [0u8; 8];
    let mut scratch = [0u8; 64];
    let mut platform = FakePlatform::default();
    let (mode, surface) = scanout_mode();
    {
        let mut machine = EvoBringup::new(
            &mut platform,
            bringup_config(Family::Ga104R570, &classes, &mut caps, &mut scratch),
        );
        for stage in [
            State::RootCaps,
            State::RegisterPushBuffers,
            State::AllocChannels,
            State::ChannelsReady,
        ] {
            assert_eq!(machine.advance_allocation().expect("advance"), stage);
        }
        let request = scanout_request(&mode, &surface);
        assert_eq!(
            machine.arm_notifiers(&request).expect("arm"),
            State::NotifiersArmed
        );
        assert_eq!(
            machine.kick(Kind::Core).expect("kick core"),
            State::CoreComplete
        );
        assert_eq!(
            machine.kick(Kind::Window).expect("kick window"),
            State::Complete
        );
        machine.teardown(true).expect("teardown");
        assert_eq!(machine.state(), State::TornDown);
    }
}

#[test]
fn evo_bringup_fault_injection_every_call_site_recovers() {
    let classes = [0x73, 0xc670, 0xc67d, 0xc67e];
    for mode in [
        FaultMode::Transport,
        FaultMode::RmStatus,
        FaultMode::AmbiguousTimeout,
    ] {
        for fail_at in 0..200usize {
            let mut caps = [0u8; 8];
            let mut scratch = [0u8; 64];
            let mut platform = FakePlatform {
                fail_at: Some(fail_at),
                mode,
                ..FakePlatform::default()
            };
            let (mode_timing, surface) = scanout_mode();
            let mut machine = EvoBringup::new(
                &mut platform,
                bringup_config(Family::Ga104R570, &classes, &mut caps, &mut scratch),
            );
            let mut failed = false;
            for _ in 0..8 {
                match machine.advance_allocation() {
                    Ok(State::ChannelsReady) => break,
                    Ok(_) => {}
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            }
            if !failed && machine.state() == State::ChannelsReady {
                let request = scanout_request(&mode_timing, &surface);
                if machine.arm_notifiers(&request).is_ok() {
                    let _ = machine.kick(Kind::Core);
                    let _ = machine.kick(Kind::Window);
                }
            }
            // Recoverable: teardown never panics and repeated calls are safe.
            let _ = machine.teardown(false);
            let _ = machine.teardown(true);
            let _ = machine.teardown(true);
            assert!(
                matches!(
                    machine.state(),
                    State::TornDown | State::Held | State::Failed
                ),
                "fail_at={fail_at} mode={mode:?} left machine in {:?} (state={:?})",
                machine.state(),
                machine.state()
            );
        }
    }
}

#[test]
fn evo_bringup_stalled_kick_is_error_and_recoverable() {
    let classes = [0x73, 0xc670, 0xc67d, 0xc67e];
    for variant in 0..3 {
        let mut caps = [0u8; 8];
        let mut scratch = [0u8; 64];
        let mut platform = FakePlatform {
            stalls: variant == 0,
            suppress_notifier: variant == 1,
            wrong_notifier: variant == 2,
            ..FakePlatform::default()
        };
        let (mode_timing, surface) = scanout_mode();
        let mut machine = EvoBringup::new(
            &mut platform,
            bringup_config(Family::Ga104R570, &classes, &mut caps, &mut scratch),
        );
        for _ in 0..4 {
            machine.advance_allocation().expect("advance");
        }
        let request = scanout_request(&mode_timing, &surface);
        machine.arm_notifiers(&request).expect("arm");
        let kicked = machine.kick(Kind::Core);
        assert!(
            kicked.is_err(),
            "variant {variant} kick must time out, got {kicked:?}"
        );
        let _ = machine.teardown(false);
        let _ = machine.teardown(true);
        assert!(matches!(
            machine.state(),
            State::TornDown | State::Held | State::Failed
        ));
    }
}
