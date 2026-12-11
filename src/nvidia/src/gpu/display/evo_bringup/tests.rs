extern crate std;

use std::{vec, vec::Vec};

use super::*;
use crate::gpu::display::{
    evo_core::{CoreModeset, RasterTiming},
    evo_window::CA7E_APERTURE_PHYSICAL_PCI_COHERENT,
    scanout_plan::SurfaceFormat,
};

#[derive(Clone, Debug, PartialEq, Eq)]
enum Call {
    Alloc(u32, u32, u32, u32, Vec<u8>),
    Control(u32, u32, u32, Vec<u8>),
    Free(u32, u32, u32),
    AllocDma(u32, u32),
    FreeDma(u32),
    Write(u32, u32, Vec<u32>),
    Read(u32, u32, usize),
    ReadCtrl(Kind, u32),
    WriteCtrl(Kind, u32, u32),
    Delay(u32),
}

#[derive(Default)]
struct FakeEvoPlatform {
    calls: Vec<Call>,
    fail: Option<usize>,
    ambiguous: bool,
    transport_failure: bool,
    stalls: bool,
    suppress_notifier: bool,
    dmas: u32,
    put: [u32; 2],
    read_after_put: [bool; 2],
    records: [[u32; 4]; 2],
}

impl FakeEvoPlatform {
    fn record(&mut self, call: Call) -> Result<(), IoError> {
        self.calls.push(call);
        if self.fail == Some(self.calls.len() - 1) {
            Err(IoError(0xf00d))
        } else {
            Ok(())
        }
    }

    fn rm(&mut self, call: Call) -> Result<(), RmError> {
        self.record(call).map_err(|_| RmError {
            transport: self.transport_failure.then_some(0xf00d),
            rm_status: if self.transport_failure {
                None
            } else {
                Some(if self.ambiguous {
                    NvStatus::TIMEOUT
                } else {
                    NvStatus::INVALID_ARGUMENT
                })
            },
        })
    }
}

impl EvoPlatform for FakeEvoPlatform {
    type DmaHandle = u32;

    fn rm_alloc(
        &mut self,
        client: u32,
        parent: u32,
        handle: u32,
        class: u32,
        params: &[u8],
    ) -> Result<(), RmError> {
        self.rm(Call::Alloc(client, parent, handle, class, params.to_vec()))
    }

    fn rm_control(
        &mut self,
        client: u32,
        object: u32,
        cmd: u32,
        params: &mut [u8],
    ) -> Result<(), RmError> {
        self.rm(Call::Control(client, object, cmd, params.to_vec()))?;
        if cmd == ROOT_CAPS {
            params[0] = 0x42;
        }
        Ok(())
    }

    fn rm_free(&mut self, client: u32, parent: u32, handle: u32) -> Result<(), RmError> {
        self.rm(Call::Free(client, parent, handle))
    }

    fn alloc_dma(&mut self, bytes: u32, align: u32) -> Result<DmaBuf<u32>, IoError> {
        self.record(Call::AllocDma(bytes, align))?;
        self.dmas += 1;
        Ok(DmaBuf {
            cpu: self.dmas,
            bus_addr: u64::from(self.dmas) * 0x1000,
            len: bytes,
        })
    }

    fn free_dma(&mut self, buf: DmaBuf<u32>) {
        self.calls.push(Call::FreeDma(buf.cpu));
    }

    fn write_dwords(&mut self, buf: DmaBuf<u32>, off: u32, words: &[u32]) -> Result<(), IoError> {
        self.record(Call::Write(buf.cpu, off, words.to_vec()))?;
        if buf.cpu >= 3 {
            self.records[(buf.cpu - 3) as usize].copy_from_slice(words);
        }
        Ok(())
    }

    fn read_dwords(
        &mut self,
        buf: DmaBuf<u32>,
        off: u32,
        words: &mut [u32],
    ) -> Result<(), IoError> {
        self.record(Call::Read(buf.cpu, off, words.len()))?;
        words.copy_from_slice(&self.records[(buf.cpu - 3) as usize]);
        Ok(())
    }

    fn read_ctrl_u32(&mut self, channel: Channel, off: u32) -> Result<u32, IoError> {
        self.record(Call::ReadCtrl(channel.kind, off))?;
        let idx = channel.kind.index();
        let put = self.put[idx];
        if put == 0 || self.stalls {
            return Ok(0);
        }
        if off == GET && !self.read_after_put[idx] {
            self.read_after_put[idx] = true;
            return Ok(0);
        }
        if !self.suppress_notifier {
            self.records[idx] = [0x8000_0002, 0, 10, 2];
        }
        Ok(put)
    }

    fn write_ctrl_u32(&mut self, channel: Channel, off: u32, value: u32) -> Result<(), IoError> {
        self.record(Call::WriteCtrl(channel.kind, off, value))?;
        self.put[channel.kind.index()] = value;
        Ok(())
    }

    fn wait_ms(&mut self, millis: u32) -> Result<(), IoError> {
        self.record(Call::Delay(millis))
    }
}

const H: Handles = Handles {
    client: 1,
    device: 2,
    internal_client: 3,
    internal_subdevice: 4,
    common: 5,
    root: 6,
    core: 7,
    window: 8,
};

fn config<'a>(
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
        handles: H,
        window_instance: 0,
        poll_budget: NonZeroU16::new(2).unwrap(),
        verified_pushbuffer_retirement: true,
        wire: match family {
            Family::Ga104R570 => R570_CHANNEL_WIRE,
            // Synthetic transport contract exercises CA sequencing only. The installed
            // GB202 firmware has not been shown to use R570 payloads.
            Family::Gb202 => ChannelWire::verified(family, 0x2080_0a58, wire::r570),
        },
    }
}

fn initialize(machine: &mut EvoBringup<'_, FakeEvoPlatform>) -> Result<(), BringupError> {
    for stage in [
        State::RootCaps,
        State::RegisterPushBuffers,
        State::AllocChannels,
        State::ChannelsReady,
    ] {
        assert_eq!(machine.advance_allocation()?, stage);
    }
    Ok(())
}

fn submit(
    machine: &mut EvoBringup<'_, FakeEvoPlatform>,
    family: Family,
) -> Result<(), BringupError> {
    let (generation, arch, core, window) = match family {
        Family::Ga104R570 => (
            Generation::Ampere,
            ScanoutArch::Ampere {
                context_dma_iso: 0x103,
                context_dma_base: 0,
            },
            NotifierAddress::BoundContextDma(0x101),
            NotifierAddress::BoundContextDma(0x102),
        ),
        Family::Gb202 => (
            Generation::Blackwell,
            ScanoutArch::Blackwell {
                aperture: CA7E_APERTURE_PHYSICAL_PCI_COHERENT,
            },
            NotifierAddress::PhysicalPciCoherent,
            NotifierAddress::PhysicalPciCoherent,
        ),
    };
    let mode = ModeTiming {
        core: CoreModeset {
            generation,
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
        pitch_bytes: 7680,
        width: 1920,
        height: 1080,
        format: SurfaceFormat::Xrgb8888,
    };
    let request = ValidatedScanout {
        arch,
        mode: &mode,
        surface: &surface,
        core_notifier: NotifierSlot {
            dma: DmaBuf {
                cpu: 3,
                bus_addr: 0x3000,
                len: 16,
            },
            address: core,
        },
        window_notifier: NotifierSlot {
            dma: DmaBuf {
                cpu: 4,
                bus_addr: 0x4000,
                len: 16,
            },
            address: window,
        },
    };
    assert_eq!(machine.arm_notifiers(&request)?, State::NotifiersArmed);
    assert_eq!(machine.kick(Kind::Core)?, State::CoreComplete);
    assert_eq!(machine.kick(Kind::Window)?, State::Complete);
    Ok(())
}

fn run(machine: &mut EvoBringup<'_, FakeEvoPlatform>, family: Family) -> Result<(), BringupError> {
    initialize(machine)?;
    assert_eq!(machine.caps_reply(), &[0x42]);
    submit(machine, family)
}

// Independent expected dwords of little-endian payloads, including all reserved zeroes.
fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

fn push_control(class: u32, address: u32) -> Call {
    let fields = if address == 0 {
        [0, 0, 0, 0, 0, 0, 0, class, 0, 0, 0, 0, 1, 0]
    } else {
        [1, 0, address, 0, 0xfff, 0, 1, class, 0, 1, 2, 0, 1, 0]
    };
    Call::Control(3, 4, 0x2080_0a58, bytes(&fields))
}

fn allocation_golden(family: Family) -> Vec<Call> {
    use Call::*;
    let [root, core, window] = family.classes();
    let channel = bytes(&[0, 0, 0, 0, 0, 0, 0, 0, 1, 0]);
    vec![
        Alloc(1, 2, 5, 0x73, vec![]),
        Alloc(1, 2, 6, root, vec![]),
        Control(1, 6, 0x5070_0709, vec![0]),
        AllocDma(4096, 4096),
        push_control(core, 0x1000),
        AllocDma(4096, 4096),
        push_control(window, 0x2000),
        Alloc(1, 6, 7, core, channel.clone()),
        Alloc(1, 6, 8, window, channel),
        ReadCtrl(Kind::Core, 0),
        ReadCtrl(Kind::Core, 4),
        ReadCtrl(Kind::Window, 0),
        ReadCtrl(Kind::Window, 4),
    ]
}

fn teardown_golden(family: Family) -> Vec<Call> {
    use Call::*;
    let [_, core, window] = family.classes();
    vec![
        Free(1, 6, 8),
        Free(1, 6, 7),
        push_control(window, 0),
        FreeDma(2),
        push_control(core, 0),
        FreeDma(1),
        Free(1, 2, 6),
        Free(1, 2, 5),
    ]
}

fn packet(methods: &[(u32, u32)]) -> Vec<u32> {
    methods
        .iter()
        .flat_map(|&(offset, value)| [(1 << 18) | offset, value])
        .collect()
}

fn submission_golden(family: Family) -> Vec<Call> {
    use Call::*;
    let ca = family == Family::Gb202;
    let mut core = vec![
        (0x300, 0x801),
        (0x1000, 0),
        (0x1004, 4),
        (0x1010, 1920),
        (0x2020, 1),
        (0x2004, 0x41),
        (0x2008, 0),
        (0x2064, 0x0465_0898),
        (0x2068, 0x0004_002b),
        (0x206c, 0x0028_00bf),
        (0x2070, 0x0460_083f),
    ];
    core.push((0x200c, 148_500_000));
    if ca {
        core.push((0x20c0, 0));
    }
    core.extend([(0x201c, 0), (0x2028, 148_500_000)]);
    if ca {
        core.push((0x20c4, 0));
    }
    core.extend([
        (0x2014, 0x11),
        (0x2048, 0),
        (0x204c, 0x0438_0780),
        (0x2058, 0x0438_0780),
        (0x205c, 0),
        (0x0200, 1),
    ]);
    let mut window = vec![
        (0x0308, 0),
        (0x0224, 0x0438_0780),
        (0x0298, 0x0438_0780),
        (0x02a4, 0x0438_0780),
        (0x0228, 0),
        (0x022c, 0xe6),
        (0x0230, 120),
    ];
    window.extend(if ca {
        [(0x0658, 0), (0x0670, 0x800d)]
    } else {
        [(0x0240, 0x103), (0x0260, 0x80)]
    });
    window.push((0x200, 1));
    let (core_setup, win_setup) = if ca {
        (
            packet(&[(0x260, 0), (0x264, 0x300d), (0x20c, 0x1000)]),
            packet(&[(0x650, 0), (0x654, 0x400d), (0x220, 0)]),
        )
    } else {
        (
            packet(&[(0x208, 0x101), (0x20c, 0x1000)]),
            packet(&[(0x21c, 0x102), (0x220, 0)]),
        )
    };
    let core_offset = if ca { 24 } else { 16 };
    vec![
        Read(3, 0, 4),
        Write(3, 0, vec![0, 0, 1, 0]),
        Read(4, 0, 4),
        Write(4, 0, vec![0, 0, 1, 0]),
        Write(1, 0, core_setup),
        Write(1, core_offset, packet(&core)),
        WriteCtrl(Kind::Core, 0, if ca { 200 } else { 176 }),
        ReadCtrl(Kind::Core, 4),
        Read(3, 0, 4),
        Delay(1),
        ReadCtrl(Kind::Core, 4),
        Read(3, 0, 4),
        Write(2, 0, win_setup),
        Write(2, core_offset, packet(&window)),
        WriteCtrl(Kind::Window, 0, if ca { 104 } else { 96 }),
        ReadCtrl(Kind::Window, 4),
        Read(4, 0, 4),
        Delay(1),
        ReadCtrl(Kind::Window, 4),
        Read(4, 0, 4),
    ]
}

fn capture_golden(family: Family) {
    let [root, core, window] = family.classes();
    let classes = [0x73, root, core, window];
    let mut fake = FakeEvoPlatform::default();
    let mut caps = [0; 1];
    let mut scratch = [0; 56];
    let mut machine = EvoBringup::new(&mut fake, config(family, &classes, &mut caps, &mut scratch));
    run(&mut machine, family).unwrap();
    assert_eq!(
        machine.teardown(false),
        Err(error(Step::Teardown, ErrorDetail::QuiescenceRequired))
    );
    machine.teardown(true).unwrap();
    machine.teardown(true).unwrap();
    assert_eq!(machine.state(), State::TornDown);
    let mut golden = allocation_golden(family);
    golden.extend(submission_golden(family));
    golden.extend(teardown_golden(family));
    assert_eq!(fake.calls, golden);
}

#[test]
fn ga104_r570_call_and_packet_golden() {
    capture_golden(Family::Ga104R570);
}

#[test]
fn gb202_ca_call_and_packet_golden_with_synthetic_firmware_wire() {
    capture_golden(Family::Gb202);
}

#[test]
fn window_rm_timeout_retains_dma_and_allocated_core_without_put() {
    let family = Family::Ga104R570;
    let classes = [0x73, 0xc670, 0xc67d, 0xc67e];
    let mut fake = FakeEvoPlatform {
        fail: Some(8),
        ambiguous: true,
        ..FakeEvoPlatform::default()
    };
    let mut caps = [0; 1];
    let mut scratch = [0; 56];
    let mut machine = EvoBringup::new(&mut fake, config(family, &classes, &mut caps, &mut scratch));
    assert_eq!(
        initialize(&mut machine),
        Err(error(
            Step::AllocChannel(Kind::Window),
            ErrorDetail::Rm(RmError {
                transport: None,
                rm_status: Some(NvStatus::TIMEOUT)
            })
        ))
    );
    assert_eq!(machine.state(), State::Held);
    assert_eq!(machine.channel(Kind::Core).unwrap().class, 0xc67d);
    assert!(machine.channel(Kind::Window).is_none());
    assert_eq!(
        machine.teardown(true),
        Err(error(Step::Teardown, ErrorDetail::ResetRequired))
    );
    assert_eq!(machine.platform.calls, allocation_golden(family)[..9]);
    machine.release_after_confirmed_reset();
    assert_eq!(&fake.calls[9..], &[Call::FreeDma(2), Call::FreeDma(1)]);
}

#[test]
fn injects_every_operation_failure_and_unwinds_only_proven_ownership() {
    let family = Family::Ga104R570;
    let classes = [0x73, 0xc670, 0xc67d, 0xc67e];
    let mut golden = allocation_golden(family);
    golden.extend(submission_golden(family));
    let startup_len = golden.len();
    golden.extend(teardown_golden(family));
    for fail in 0..golden.len() {
        if matches!(golden[fail], Call::FreeDma(_)) {
            continue;
        }
        let mut fake = FakeEvoPlatform {
            fail: Some(fail),
            ..FakeEvoPlatform::default()
        };
        let mut caps = [0; 1];
        let mut scratch = [0; 56];
        let mut machine =
            EvoBringup::new(&mut fake, config(family, &classes, &mut caps, &mut scratch));
        if fail >= startup_len {
            run(&mut machine, family).unwrap();
            machine.teardown(true).unwrap_err();
        } else {
            run(&mut machine, family).unwrap_err();
        }
        assert_eq!(machine.platform.calls, golden[..=fail]);
        if machine.state() == State::Held {
            assert_eq!(
                machine.teardown(true),
                Err(error(Step::Teardown, ErrorDetail::ResetRequired))
            );
            assert_eq!(machine.platform.calls.len(), fail + 1);
        } else {
            machine.teardown(false).unwrap();
            // Acquisition flags are set only after the corresponding call succeeds.
            let mut tail = Vec::new();
            if fail > 8 {
                tail.push(Call::Free(1, 6, 8));
            }
            if fail > 7 {
                tail.push(Call::Free(1, 6, 7));
            }
            if fail > 6 {
                tail.push(push_control(0xc67e, 0));
            }
            if fail > 5 {
                tail.push(Call::FreeDma(2));
            }
            if fail > 4 {
                tail.push(push_control(0xc67d, 0));
            }
            if fail > 3 {
                tail.push(Call::FreeDma(1));
            }
            if fail > 1 {
                tail.push(Call::Free(1, 2, 6));
            }
            if fail > 0 {
                tail.push(Call::Free(1, 2, 5));
            }
            assert_eq!(
                &machine.platform.calls[fail + 1..],
                tail,
                "operation {fail}"
            );
        }
    }
}

#[test]
fn get_without_finished_and_stuck_get_both_exhaust_budget() {
    for stalls in [true, false] {
        let family = Family::Ga104R570;
        let mut fake = FakeEvoPlatform {
            stalls,
            suppress_notifier: true,
            ..FakeEvoPlatform::default()
        };
        let mut caps = [0; 1];
        let mut scratch = [0; 56];
        let classes = [0x73, 0xc670, 0xc67d, 0xc67e];
        let mut machine =
            EvoBringup::new(&mut fake, config(family, &classes, &mut caps, &mut scratch));
        assert_eq!(
            run(&mut machine, family),
            Err(error(Step::Wait(Kind::Core), ErrorDetail::Timeout))
        );
        assert_eq!(machine.state(), State::Held);
        assert_eq!(
            machine.teardown(true),
            Err(error(Step::Teardown, ErrorDetail::ResetRequired))
        );
        let mut golden = allocation_golden(family);
        golden.extend_from_slice(&submission_golden(family)[..12]);
        assert_eq!(fake.calls, golden);
    }
}

#[test]
fn rejects_cross_family_wire_and_missing_classes_before_rm() {
    for classes in [[0x73, 0xca70, 0xca7d, 0xca7e], [0x73, 0xc670, 0xc67d, 0]] {
        let mut fake = FakeEvoPlatform::default();
        let mut caps = [0; 1];
        let mut scratch = [0; 56];
        let family = if classes[1] == 0xca70 {
            Family::Gb202
        } else {
            Family::Ga104R570
        };
        let mut conf = config(family, &classes, &mut caps, &mut scratch);
        conf.wire = R570_CHANNEL_WIRE;
        let mut machine = EvoBringup::new(&mut fake, conf);
        assert_eq!(
            machine.advance_allocation(),
            Err(error(Step::Classes, ErrorDetail::UnsupportedConfiguration))
        );
        machine.teardown(false).unwrap();
        assert!(fake.calls.is_empty());
    }
}

#[test]
fn unverified_retirement_keeps_registered_pages_pinned() {
    let family = Family::Ga104R570;
    let classes = [0x73, 0xc670, 0xc67d, 0xc67e];
    let mut fake = FakeEvoPlatform::default();
    let mut caps = [0; 1];
    let mut scratch = [0; 56];
    let mut conf = config(family, &classes, &mut caps, &mut scratch);
    conf.verified_pushbuffer_retirement = false;
    let mut machine = EvoBringup::new(&mut fake, conf);
    initialize(&mut machine).unwrap();
    assert_eq!(
        machine.teardown(false),
        Err(error(
            Step::UnregisterPushBuffer(Kind::Window),
            ErrorDetail::ResetRequired
        ))
    );
    assert_eq!(machine.state(), State::Held);
    assert_eq!(
        &machine.platform.calls[13..],
        &[Call::Free(1, 6, 8), Call::Free(1, 6, 7)]
    );
    machine.release_after_confirmed_reset();
    assert_eq!(&fake.calls[15..], &[Call::FreeDma(2), Call::FreeDma(1)]);
}

#[test]
fn unconfirmed_registration_keeps_its_buffer_pinned_until_reset() {
    let family = Family::Ga104R570;
    let classes = [0x73, 0xc670, 0xc67d, 0xc67e];
    let mut fake = FakeEvoPlatform {
        fail: Some(4),
        transport_failure: true,
        ..FakeEvoPlatform::default()
    };
    let mut caps = [0; 1];
    let mut scratch = [0; 56];
    let mut machine = EvoBringup::new(&mut fake, config(family, &classes, &mut caps, &mut scratch));
    assert_eq!(
        initialize(&mut machine),
        Err(error(
            Step::RegisterPushBuffer(Kind::Core),
            ErrorDetail::Rm(RmError {
                transport: Some(0xf00d),
                rm_status: None
            })
        ))
    );
    assert_eq!(machine.state(), State::Held);
    assert_eq!(
        machine.teardown(false),
        Err(error(Step::Teardown, ErrorDetail::ResetRequired))
    );
    assert_eq!(machine.platform.calls, allocation_golden(family)[..5]);
    machine.release_after_confirmed_reset();
    assert_eq!(&fake.calls[5..], &[Call::FreeDma(1)]);
}
