#![forbid(unsafe_code)]

//! Staged, single-owner EVO channel bring-up. The platform owns every hardware effect.

use core::num::NonZeroU16;

use nv_win_abi::NvStatus;

use super::{
    evo_core::{self, Generation},
    evo_notifier::{self, NotifierClass, NotifierStatus},
    evo_ring::{PushRing, RingError, RingWrite, DEFAULT_RING_BYTES},
    evo_window,
    scanout_plan::{self, ModeTiming, ScanoutArch, ScanoutPlanError, SurfaceDesc},
};

mod wire;
pub use wire::{ChannelRequest, ChannelWire, WireAction, R570_CHANNEL_WIRE};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RmError {
    pub transport: Option<u32>,
    pub rm_status: Option<NvStatus>,
}

impl RmError {
    fn uncertain(self) -> bool {
        self.transport.is_some()
            || self.rm_status.is_none()
            || self.rm_status == Some(NvStatus::TIMEOUT)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IoError(pub u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaBuf<H> {
    pub cpu: H,
    pub bus_addr: u64,
    pub len: u32,
}

pub trait EvoPlatform {
    type DmaHandle: Copy;

    /// Return success only after both transport and RM report success.
    fn rm_alloc(
        &mut self,
        client: u32,
        parent: u32,
        handle: u32,
        class: u32,
        params: &[u8],
    ) -> Result<(), RmError>;
    fn rm_control(
        &mut self,
        client: u32,
        object: u32,
        cmd: u32,
        params: &mut [u8],
    ) -> Result<(), RmError>;
    fn rm_free(&mut self, client: u32, parent: u32, handle: u32) -> Result<(), RmError>;
    /// Allocate a distinct, zeroed, pinned, coherent display-visible buffer.
    fn alloc_dma(&mut self, bytes: u32, align: u32) -> Result<DmaBuf<Self::DmaHandle>, IoError>;
    fn free_dma(&mut self, buf: DmaBuf<Self::DmaHandle>);
    fn write_dwords(
        &mut self,
        buf: DmaBuf<Self::DmaHandle>,
        byte_off: u32,
        words: &[u32],
    ) -> Result<(), IoError>;
    /// Return a coherent snapshot for notifier polling.
    fn read_dwords(
        &mut self,
        buf: DmaBuf<Self::DmaHandle>,
        byte_off: u32,
        words: &mut [u32],
    ) -> Result<(), IoError>;
    fn read_ctrl_u32(&mut self, channel: Channel, byte_off: u32) -> Result<u32, IoError>;
    /// Order preceding DMA writes before a PUT store. On error PUT may have reached hardware.
    fn write_ctrl_u32(
        &mut self,
        channel: Channel,
        byte_off: u32,
        value: u32,
    ) -> Result<(), IoError>;
    /// A bounded single delay/yield, called only at a platform-appropriate IRQL.
    fn wait_ms(&mut self, millis: u32) -> Result<(), IoError>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Core,
    Window,
}

impl Kind {
    const FORWARD: [Self; 2] = [Self::Core, Self::Window];
    const REVERSE: [Self; 2] = [Self::Window, Self::Core];

    fn index(self) -> usize {
        match self {
            Self::Core => 0,
            Self::Window => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Channel {
    pub kind: Kind,
    pub class: u32,
    pub handle: u32,
    pub instance: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Ga104R570,
    Gb202,
}

impl Family {
    pub const fn classes(self) -> [u32; 3] {
        // source: clc670.h:32, clc67d.h:32, clc67e.h:32, clca70.h:32, clca7d.h:32, clca7e.h:32
        match self {
            Self::Ga104R570 => [0xc670, 0xc67d, 0xc67e],
            Self::Gb202 => [0xca70, 0xca7d, 0xca7e],
        }
    }

    fn notifier_class(self, kind: Kind) -> NotifierClass {
        match (self, kind) {
            (Self::Ga104R570, Kind::Core) => NotifierClass::C67dCore,
            (Self::Ga104R570, Kind::Window) => NotifierClass::C67eWindow,
            (Self::Gb202, Kind::Core) => NotifierClass::Ca7dCore,
            (Self::Gb202, Kind::Window) => NotifierClass::Ca7eWindow,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Handles {
    /// Display client and device owned by the platform.
    pub client: u32,
    pub device: u32,
    pub internal_client: u32,
    pub internal_subdevice: u32,
    /// Fresh handles reserved for this run.
    pub common: u32,
    pub root: u32,
    pub core: u32,
    pub window: u32,
}

pub struct Config<'a> {
    pub family: Family,
    pub handles: Handles,
    /// Class list obtained from the matching device and firmware.
    pub supported_classes: &'a [u32],
    pub window_instance: u8,
    /// Firmware-specific payload for GET_CAPS_V2. Exposed back to the caller for route validation.
    pub caps_params: &'a mut [u8],
    pub wire: ChannelWire,
    pub wire_scratch: &'a mut [u8],
    pub poll_budget: NonZeroU16,
    /// Set only after the platform has verified PB invalidation + RM free quiesce fetches.
    /// Retirement releases the DMA with no RM control: X9 proved no open
    /// source ever sends a pushbuffer unregister.
    pub verified_pushbuffer_retirement: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Classes,
    RootCaps,
    RegisterPushBuffers,
    AllocChannels,
    ChannelsReady,
    NotifiersArmed,
    CoreComplete,
    Complete,
    Failed,
    Held,
    TornDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Classes,
    AllocCommon,
    AllocRoot,
    RootCaps,
    AllocDma(Kind),
    RegisterPushBuffer(Kind),
    AllocChannel(Kind),
    InitialControl(Kind),
    Plan,
    Arm(Kind),
    Kick(Kind),
    Wait(Kind),
    FreeChannel(Kind),
    RetirePushBuffer(Kind),
    FreeRoot,
    FreeCommon,
    Teardown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorDetail {
    WrongState,
    UnsupportedConfiguration,
    Wire,
    InvalidDma,
    InvalidControlState,
    Rm(RmError),
    Io(IoError),
    Plan(ScanoutPlanError),
    Ring(RingError),
    Notifier(evo_notifier::NotifierError),
    Timeout,
    QuiescenceRequired,
    ResetRequired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BringupError {
    pub step: Step,
    pub detail: ErrorDetail,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifierAddress {
    /// C6 context DMA bound to the channel, with the slot at context-relative offset zero.
    BoundContextDma(u32),
    /// CA PCI-coherent display address supplied by the platform.
    PhysicalPciCoherent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotifierSlot<H> {
    pub dma: DmaBuf<H>,
    pub address: NotifierAddress,
}

/// Caller attests the mode, link, surface residency and selected UPDATE policy are validated.
/// This compatibility request does not carry G5-2's trained-link, ctxdma
/// descriptor, or window-ownership inputs; it must not be used as the
/// from-scratch GA104 first-modeset request. That path uses
/// `evo_method_stream::FirstModeset` until a source-compatible typed runtime
/// request can carry all of those inputs.
pub struct ValidatedScanout<'a, H> {
    pub arch: ScanoutArch,
    pub mode: &'a ModeTiming,
    pub surface: &'a SurfaceDesc,
    pub core_notifier: NotifierSlot<H>,
    pub window_notifier: NotifierSlot<H>,
}

const NOTIFIER_SETUP_DWORDS: usize = 6;
const CORE_WORDS: usize = scanout_plan::MAX_CORE_DWORDS;
const WINDOW_WORDS: usize = scanout_plan::MAX_WINDOW_DWORDS;
// source: clc67d.h:76–79, clc67e.h:49–52, clca7d.h:76–79, clca7e.h:49–52
const PUT: u32 = 0;
const GET: u32 = 4;
// source: cl0073.h:32; ctrl5070/ctrl5070system.h:71
const COMMON_CLASS: u32 = 0x73;
const ROOT_CAPS: u32 = 0x5070_0709;

struct Resources<H> {
    common: bool,
    root: bool,
    push: [Option<DmaBuf<H>>; 2],
    registered: [bool; 2],
    allocated: [bool; 2],
}

impl<H: Copy> Resources<H> {
    const fn empty() -> Self {
        Self {
            common: false,
            root: false,
            push: [None; 2],
            registered: [false; 2],
            allocated: [false; 2],
        }
    }
}

struct ChannelPlan<H> {
    slot: NotifierSlot<H>,
    setup: [u32; NOTIFIER_SETUP_DWORDS],
    setup_count: usize,
}

struct Pending<H> {
    slots: [ChannelPlan<H>; 2],
    core: [u32; CORE_WORDS],
    window: [u32; WINDOW_WORDS],
    lengths: scanout_plan::ScanoutPlan,
    mode: ModeTiming,
}

/// Keep this object and the caller's dependent allocations alive through teardown.
/// Dropping it performs no I/O. The platform must retain pins until explicit release.
pub struct EvoBringup<'a, T: EvoPlatform> {
    platform: &'a mut T,
    config: Config<'a>,
    state: State,
    resources: Resources<T::DmaHandle>,
    pending: Option<Pending<T::DmaHandle>>,
    rings: [PushRing; 2],
    put_attempted: bool,
}

impl<'a, T: EvoPlatform> EvoBringup<'a, T> {
    pub fn new(platform: &'a mut T, config: Config<'a>) -> Self {
        Self {
            platform,
            config,
            state: State::Classes,
            resources: Resources::empty(),
            pending: None,
            rings: [PushRing::default(), PushRing::default()],
            put_attempted: false,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Inspect the firmware-specific caps reply before approving a route.
    pub fn caps_reply(&self) -> &[u8] {
        self.config.caps_params
    }

    /// Allows the owner to bind and configure prerequisites between stages.
    /// Reserve submission and resource destruction for the state machine while it owns them.
    pub fn platform_mut(&mut self) -> &mut T {
        self.platform
    }

    pub fn channel(&self, kind: Kind) -> Option<Channel> {
        self.resources
            .allocated
            .get(kind.index())
            .copied()
            .unwrap_or(false)
            .then(|| self.channel_id(kind))
    }

    fn channel_id(&self, kind: Kind) -> Channel {
        let handles = self.config.handles;
        let [_, core, window] = self.config.family.classes();
        match kind {
            Kind::Core => Channel {
                kind,
                class: core,
                handle: handles.core,
                instance: 0,
            },
            Kind::Window => Channel {
                kind,
                class: window,
                handle: handles.window,
                instance: u32::from(self.config.window_instance),
            },
        }
    }

    /// Executes one allocation gate. Successful channel allocation never submits an UPDATE.
    pub fn advance_allocation(&mut self) -> Result<State, BringupError> {
        let (result, next) = match self.state {
            State::Classes => (self.validate_classes(), State::RootCaps),
            State::RootCaps => (self.alloc_root(), State::RegisterPushBuffers),
            State::RegisterPushBuffers => (self.register_pushbuffers(), State::AllocChannels),
            State::AllocChannels => (self.alloc_channels(), State::ChannelsReady),
            _ => return Err(error(Step::Classes, ErrorDetail::WrongState)),
        };
        self.transition(result, next)
    }

    fn transition(
        &mut self,
        result: Result<(), BringupError>,
        next: State,
    ) -> Result<State, BringupError> {
        match result {
            Ok(()) => {
                self.state = next;
                Ok(next)
            }
            Err(failure) => {
                self.state = if matches!(failure.detail, ErrorDetail::Rm(rm) if rm.uncertain()) {
                    State::Held
                } else {
                    State::Failed
                };
                Err(failure)
            }
        }
    }

    fn validate_classes(&self) -> Result<(), BringupError> {
        let [root, core, window] = self.config.family.classes();
        let h = self.config.handles;
        let distinct = [h.client, h.device, h.common, h.root, h.core, h.window];
        if ![COMMON_CLASS, root, core, window]
            .iter()
            .all(|c| self.config.supported_classes.contains(c))
            || self.config.caps_params.is_empty()
            || self.config.wire_scratch.is_empty()
            || !self.config.wire.supports(self.config.family)
            || h.internal_client == 0
            || h.internal_subdevice == 0
            || distinct.iter().enumerate().any(|(index, h)| {
                *h == 0 || distinct.get(..index).is_some_and(|seen| seen.contains(h))
            })
            || self.config.window_instance >= 32
        {
            return Err(error(Step::Classes, ErrorDetail::UnsupportedConfiguration));
        }
        Ok(())
    }

    fn alloc_root(&mut self) -> Result<(), BringupError> {
        let h = self.config.handles;
        self.platform
            .rm_alloc(h.client, h.device, h.common, COMMON_CLASS, &[])
            .map_err(|e| error(Step::AllocCommon, ErrorDetail::Rm(e)))?;
        self.resources.common = true;
        self.platform
            .rm_alloc(
                h.client,
                h.device,
                h.root,
                self.config.family.classes()[0],
                &[],
            )
            .map_err(|e| error(Step::AllocRoot, ErrorDetail::Rm(e)))?;
        self.resources.root = true;
        self.platform
            .rm_control(h.client, h.root, ROOT_CAPS, self.config.caps_params)
            .map_err(|e| error(Step::RootCaps, ErrorDetail::Rm(e)))
    }

    fn register_pushbuffers(&mut self) -> Result<(), BringupError> {
        for kind in Kind::FORWARD {
            let dma = self
                .platform
                .alloc_dma(DEFAULT_RING_BYTES, DEFAULT_RING_BYTES)
                .map_err(|e| error(Step::AllocDma(kind), ErrorDetail::Io(e)))?;
            let overlaps = self
                .resources
                .push
                .iter()
                .flatten()
                .any(|other| !disjoint(*other, dma));
            if let Some(slot) = self.resources.push.get_mut(kind.index()) {
                *slot = Some(dma);
            }
            if overlaps || !valid_dma(dma, DEFAULT_RING_BYTES, DEFAULT_RING_BYTES) {
                return Err(error(Step::AllocDma(kind), ErrorDetail::InvalidDma));
            }
            self.pushbuffer_control(
                kind,
                WireAction::Register(dma.bus_addr),
                Step::RegisterPushBuffer(kind),
            )?;
            if let Some(flag) = self.resources.registered.get_mut(kind.index()) {
                *flag = true;
            }
        }
        Ok(())
    }

    fn pushbuffer_control(
        &mut self,
        kind: Kind,
        action: WireAction,
        step: Step,
    ) -> Result<(), BringupError> {
        let channel = self.channel_id(kind);
        let data = self
            .config
            .wire
            .encode(channel, action, self.config.wire_scratch)
            .ok_or_else(|| error(step, ErrorDetail::Wire))?;
        let h = self.config.handles;
        self.platform
            .rm_control(
                h.internal_client,
                h.internal_subdevice,
                self.config.wire.pushbuffer_cmd,
                data,
            )
            .map_err(|e| error(step, ErrorDetail::Rm(e)))
    }

    fn alloc_channels(&mut self) -> Result<(), BringupError> {
        let h = self.config.handles;
        for kind in Kind::FORWARD {
            let channel = self.channel_id(kind);
            let step = Step::AllocChannel(kind);
            let data = self
                .config
                .wire
                .encode(channel, WireAction::Allocate, self.config.wire_scratch)
                .ok_or_else(|| error(step, ErrorDetail::Wire))?;
            self.platform
                .rm_alloc(h.client, h.root, channel.handle, channel.class, data)
                .map_err(|e| error(step, ErrorDetail::Rm(e)))?;
            if let Some(flag) = self.resources.allocated.get_mut(kind.index()) {
                *flag = true;
            }
        }
        for kind in Kind::FORWARD {
            let step = Step::InitialControl(kind);
            let channel = self.channel_id(kind);
            for offset in [PUT, GET] {
                if self
                    .platform
                    .read_ctrl_u32(channel, offset)
                    .map_err(|e| error(step, ErrorDetail::Io(e)))?
                    != 0
                {
                    return Err(error(step, ErrorDetail::InvalidControlState));
                }
            }
        }
        Ok(())
    }

    /// The slots are platform-owned and stay pinned through teardown or confirmed reset.
    pub fn arm_notifiers(
        &mut self,
        request: &ValidatedScanout<'_, T::DmaHandle>,
    ) -> Result<State, BringupError> {
        if self.state != State::ChannelsReady {
            return Err(error(Step::Plan, ErrorDetail::WrongState));
        }
        let result = self.prepare(request);
        self.transition(result, State::NotifiersArmed)
    }

    fn prepare(
        &mut self,
        request: &ValidatedScanout<'_, T::DmaHandle>,
    ) -> Result<(), BringupError> {
        let expected = match self.config.family {
            Family::Ga104R570 => Generation::Ampere,
            Family::Gb202 => Generation::Blackwell,
        };
        if request.mode.core.generation != expected
            || request.mode.core.window != self.config.window_instance
            || !disjoint(request.core_notifier.dma, request.window_notifier.dma)
            || self.resources.push.iter().flatten().any(|push| {
                !disjoint(*push, request.core_notifier.dma)
                    || !disjoint(*push, request.window_notifier.dma)
            })
        {
            return Err(error(Step::Plan, ErrorDetail::UnsupportedConfiguration));
        }
        let mut core = [0; CORE_WORDS];
        let mut window = [0; WINDOW_WORDS];
        let lengths = scanout_plan::plan_scanout(
            request.arch,
            request.mode,
            request.surface,
            &mut core,
            &mut window,
        )
        .map_err(|e| error(Step::Plan, ErrorDetail::Plan(e)))?;
        let slots = [
            notifier_plan(self.config.family, Kind::Core, request.core_notifier)?,
            notifier_plan(self.config.family, Kind::Window, request.window_notifier)?,
        ];
        for (plan, kind) in slots.iter().zip(Kind::FORWARD) {
            arm_slot(self.platform, plan.slot.dma, kind)?;
        }
        self.pending = Some(Pending {
            slots,
            core,
            window,
            lengths,
            mode: *request.mode,
        });
        Ok(())
    }

    /// Publishes one complete stream and waits for both GET and the completion notifier.
    pub fn kick(&mut self, kind: Kind) -> Result<State, BringupError> {
        let step = Step::Kick(kind);
        let next = match (self.state, kind) {
            (State::NotifiersArmed, Kind::Core) => State::CoreComplete,
            (State::CoreComplete, Kind::Window) => State::Complete,
            _ => return Err(error(step, ErrorDetail::WrongState)),
        };
        let result = self.publish(kind, None).and_then(|()| self.poll(kind));
        self.submit_result(result, next)?;
        Ok(next)
    }

    fn submit_result(
        &mut self,
        result: Result<(), BringupError>,
        next: State,
    ) -> Result<(), BringupError> {
        match result {
            Ok(()) => {
                self.state = next;
                Ok(())
            }
            Err(failure) => {
                self.state = if self.put_attempted {
                    State::Held
                } else {
                    State::Failed
                };
                Err(failure)
            }
        }
    }

    /// Publishes both halves of the interlock before polling either channel.
    /// The caller verifies the route and that no cursor, immediate channel
    /// or flip-transition workaround participates in this update.
    pub fn kick_interlocked(&mut self) -> Result<(), BringupError> {
        if self.state != State::NotifiersArmed {
            return Err(error(Step::Kick(Kind::Core), ErrorDetail::WrongState));
        }
        let plan = self
            .pending
            .as_ref()
            .ok_or_else(|| error(Step::Plan, ErrorDetail::WrongState))?;
        // source: clc67d.h:89–91, clc67e.h:53–56, clca7d.h:89–91, clca7e.h:53–56
        if plan.mode.core.update_flags != evo_core::release_elv(plan.mode.core.generation)
            || plan.mode.window_update_flags
                != evo_window::release_elv(self.config.family == Family::Gb202)
        {
            return Err(error(Step::Plan, ErrorDetail::UnsupportedConfiguration));
        }
        let core = evo_core::window_interlock(plan.mode.core.generation, plan.mode.core.window)
            .ok_or_else(|| error(Step::Plan, ErrorDetail::UnsupportedConfiguration))?;
        let window = evo_window::interlock(
            self.config.family == Family::Gb202,
            Some(plan.mode.core.window),
        )
        .ok_or_else(|| error(Step::Plan, ErrorDetail::UnsupportedConfiguration))?;
        let result = self
            .publish(Kind::Core, Some(core))
            .and_then(|()| self.publish(Kind::Window, Some(window)))
            .and_then(|()| self.poll(Kind::Core))
            .and_then(|()| self.poll(Kind::Window));
        self.submit_result(result, State::Complete)
    }

    /// Reuses the committed mode and completes a Window-only flip. The caller
    /// verifies residency, producer completion and any layout transition.
    pub fn flip_window(
        &mut self,
        arch: ScanoutArch,
        surface: &SurfaceDesc,
    ) -> Result<(), BringupError> {
        let kind = Kind::Window;
        let step = Step::Kick(kind);
        if self.state != State::Complete {
            return Err(error(step, ErrorDetail::WrongState));
        }
        let plan = self
            .pending
            .as_mut()
            .ok_or_else(|| error(step, ErrorDetail::WrongState))?;
        if plan.mode.window_update_flags
            != evo_window::release_elv(self.config.family == Family::Gb202)
        {
            return Err(error(Step::Plan, ErrorDetail::UnsupportedConfiguration));
        }
        plan.lengths.window_dwords =
            scanout_plan::plan_window(arch, &plan.mode, surface, &mut plan.window)
                .map_err(|e| error(Step::Plan, ErrorDetail::Plan(e)))?;
        let dma = plan
            .slots
            .get(kind.index())
            .ok_or_else(|| error(step, ErrorDetail::WrongState))?
            .slot
            .dma;
        let result = arm_slot(self.platform, dma, kind)
            .and_then(|()| {
                self.publish(
                    kind,
                    evo_window::interlock(self.config.family == Family::Gb202, None),
                )
            })
            .and_then(|()| self.poll(kind));
        self.submit_result(result, State::Complete)
    }

    fn publish(&mut self, kind: Kind, masks: Option<[u32; 4]>) -> Result<(), BringupError> {
        let step = Step::Kick(kind);
        let channel = self.channel_id(kind);
        let idx = kind.index();
        let plan = self
            .pending
            .as_ref()
            .ok_or_else(|| error(step, ErrorDetail::WrongState))?;
        let push = self
            .resources
            .push
            .get(idx)
            .copied()
            .flatten()
            .ok_or_else(|| error(step, ErrorDetail::WrongState))?;
        let notify = plan
            .slots
            .get(idx)
            .ok_or_else(|| error(step, ErrorDetail::Wire))?;
        let words = match kind {
            Kind::Core => plan.core.get(..plan.lengths.core_dwords),
            Kind::Window => plan.window.get(..plan.lengths.window_dwords),
        }
        .ok_or_else(|| error(step, ErrorDetail::Wire))?;
        let (before_update, update) = words
            .split_at_checked(words.len().saturating_sub(2))
            .ok_or_else(|| error(step, ErrorDetail::Wire))?;
        if update.len() != 2 {
            return Err(error(step, ErrorDetail::Wire));
        }
        let setup = notify
            .setup
            .get(..notify.setup_count)
            .ok_or_else(|| error(step, ErrorDetail::Wire))?;
        let masks = masks.as_ref().map_or(&[][..], |masks| &masks[..]);
        let ring = self
            .rings
            .get_mut(idx)
            .ok_or_else(|| error(step, ErrorDetail::InvalidControlState))?;
        let reservation = ring
            .reserve((words.len() + setup.len() + masks.len()) as u32)
            .map_err(|e| error(step, ErrorDetail::Ring(e)))?;
        let RingWrite::Packet { byte_offset, .. } = reservation.write() else {
            return Err(error(step, ErrorDetail::InvalidControlState));
        };
        let mut offset = byte_offset;
        let parts = if masks.is_empty() {
            [setup, words, &[], &[]]
        } else {
            [setup, before_update, masks, update]
        };
        for part in parts.into_iter().filter(|part| !part.is_empty()) {
            self.platform
                .write_dwords(push, offset, part)
                .map_err(|e| error(step, ErrorDetail::Io(e)))?;
            offset += (part.len() as u32) * 4;
        }
        let put = ring
            .publish(reservation)
            .map_err(|e| error(step, ErrorDetail::Ring(e)))?;
        self.put_attempted = true;
        self.platform
            .write_ctrl_u32(channel, PUT, put)
            .map_err(|e| error(step, ErrorDetail::Io(e)))
    }

    fn poll(&mut self, kind: Kind) -> Result<(), BringupError> {
        let step = Step::Wait(kind);
        let channel = self.channel_id(kind);
        let idx = kind.index();
        let pending = self
            .pending
            .as_ref()
            .ok_or_else(|| error(step, ErrorDetail::WrongState))?;
        let dma = pending
            .slots
            .get(idx)
            .ok_or_else(|| error(step, ErrorDetail::WrongState))?
            .slot
            .dma;
        let budget = self.config.poll_budget.get();
        for attempt in 0..budget {
            let get = self
                .platform
                .read_ctrl_u32(channel, GET)
                .map_err(|e| error(step, ErrorDetail::Io(e)))?;
            let ring = self
                .rings
                .get_mut(idx)
                .ok_or_else(|| error(step, ErrorDetail::InvalidControlState))?;
            ring.observe_get(get)
                .map_err(|e| error(step, ErrorDetail::Ring(e)))?;
            let mut slot = [0; evo_notifier::NOTIFIER_DWORDS];
            self.platform
                .read_dwords(dma, 0, &mut slot)
                .map_err(|e| error(step, ErrorDetail::Io(e)))?;
            let notifier =
                evo_notifier::decode_notifier(self.config.family.notifier_class(kind), &slot)
                    .map_err(|e| error(step, ErrorDetail::Notifier(e)))?;
            if ring.is_idle() && notifier.status == NotifierStatus::Finished {
                return Ok(());
            }
            if attempt + 1 < budget {
                self.platform
                    .wait_ms(1)
                    .map_err(|e| error(step, ErrorDetail::Io(e)))?;
            }
        }
        Err(error(step, ErrorDetail::Timeout))
    }

    /// After a PUT, the caller must disable scanout, synchronize interrupts and prove quiescence.
    /// An ambiguous result requires reset/unload proof, even if the caller says scanout is quiet.
    pub fn teardown(&mut self, scanout_quiesced: bool) -> Result<(), BringupError> {
        if self.state == State::Held {
            return Err(error(Step::Teardown, ErrorDetail::ResetRequired));
        }
        if self.put_attempted && !scanout_quiesced {
            return Err(error(Step::Teardown, ErrorDetail::QuiescenceRequired));
        }
        match self.unwind() {
            Ok(()) => {
                self.pending = None;
                self.state = State::TornDown;
                Ok(())
            }
            Err(e) => {
                self.state = State::Held;
                Err(e)
            }
        }
    }

    fn unwind(&mut self) -> Result<(), BringupError> {
        let h = self.config.handles;
        for kind in Kind::REVERSE {
            let idx = kind.index();
            if self.resources.allocated.get(idx).copied().unwrap_or(false) {
                self.platform
                    .rm_free(h.client, h.root, self.channel_id(kind).handle)
                    .map_err(|e| error(Step::FreeChannel(kind), ErrorDetail::Rm(e)))?;
                if let Some(flag) = self.resources.allocated.get_mut(idx) {
                    *flag = false;
                }
            }
        }
        for kind in Kind::REVERSE {
            let idx = kind.index();
            if self.resources.registered.get(idx).copied().unwrap_or(false) {
                // X9: retirement releases the DMA with NO RM control — no
                // open source (nouveau fini, RM destructor, nvkms free)
                // ever sends a pushbuffer unregister. The retirement proof
                // gate stays: DMA is released only with platform proof.
                let step = Step::RetirePushBuffer(kind);
                if !self.config.verified_pushbuffer_retirement {
                    return Err(error(step, ErrorDetail::ResetRequired));
                }
                if let Some(flag) = self.resources.registered.get_mut(idx) {
                    *flag = false;
                }
            }
            if let Some(dma) = self
                .resources
                .push
                .get_mut(idx)
                .and_then(|slot| slot.take())
            {
                self.platform.free_dma(dma);
            }
        }
        if self.resources.root {
            self.platform
                .rm_free(h.client, h.device, h.root)
                .map_err(|e| error(Step::FreeRoot, ErrorDetail::Rm(e)))?;
            self.resources.root = false;
        }
        if self.resources.common {
            self.platform
                .rm_free(h.client, h.device, h.common)
                .map_err(|e| error(Step::FreeCommon, ErrorDetail::Rm(e)))?;
            self.resources.common = false;
        }
        Ok(())
    }

    /// Release software ownership after the platform proves the firmware/engine reset or
    /// unload destroyed the RM objects and stopped all accesses to their backing memory.
    pub fn release_after_confirmed_reset(&mut self) {
        for kind in Kind::REVERSE {
            if let Some(dma) = self
                .resources
                .push
                .get_mut(kind.index())
                .and_then(|slot| slot.take())
            {
                self.platform.free_dma(dma);
            }
        }
        self.resources = Resources::empty();
        self.pending = None;
        self.state = State::TornDown;
    }
}

fn arm_slot<T: EvoPlatform>(
    platform: &mut T,
    dma: DmaBuf<T::DmaHandle>,
    kind: Kind,
) -> Result<(), BringupError> {
    let step = Step::Arm(kind);
    let mut slot = [0; evo_notifier::NOTIFIER_DWORDS];
    platform
        .read_dwords(dma, 0, &mut slot)
        .map_err(|e| error(step, ErrorDetail::Io(e)))?;
    evo_notifier::arm_notifier(&mut slot).map_err(|e| error(step, ErrorDetail::Notifier(e)))?;
    platform
        .write_dwords(dma, 0, &slot)
        .map_err(|e| error(step, ErrorDetail::Io(e)))
}

fn error(step: Step, detail: ErrorDetail) -> BringupError {
    BringupError { step, detail }
}

fn valid_dma<H>(dma: DmaBuf<H>, bytes: u32, align: u32) -> bool {
    dma.len >= bytes
        && dma.bus_addr != 0
        && dma.bus_addr.is_multiple_of(u64::from(align))
        && dma.bus_addr.checked_add(u64::from(dma.len)).is_some()
}

fn disjoint<H>(a: DmaBuf<H>, b: DmaBuf<H>) -> bool {
    a.bus_addr.saturating_add(u64::from(a.len)) <= b.bus_addr
        || b.bus_addr.saturating_add(u64::from(b.len)) <= a.bus_addr
}

fn notifier_plan<H: Copy>(
    family: Family,
    kind: Kind,
    slot: NotifierSlot<H>,
) -> Result<ChannelPlan<H>, BringupError> {
    let step = Step::Arm(kind);
    if !valid_dma(slot.dma, 16, 16) {
        return Err(error(step, ErrorDetail::InvalidDma));
    }
    // source: clc67d.h:126–135, clc67e.h:119–125, clca7d.h:129–134,298–309,
    // clca7e.h:119–122,851–862; nvkms-evo4.c:1790–1854
    let control = match kind {
        Kind::Core => (0x020c, 0x1000),
        Kind::Window => (0x0220, 0),
    };
    let (setup, setup_count) = match (family, slot.address) {
        (Family::Ga104R570, NotifierAddress::BoundContextDma(handle)) if handle != 0 => {
            let context = match kind {
                Kind::Core => 0x0208,
                Kind::Window => 0x021c,
            };
            (
                [method(context), handle, method(control.0), control.1, 0, 0],
                4,
            )
        }
        (Family::Gb202, NotifierAddress::PhysicalPciCoherent) => {
            let high = match kind {
                Kind::Core => 0x0260,
                Kind::Window => 0x0650,
            };
            let address = slot.dma.bus_addr;
            (
                [
                    method(high),
                    (address >> 32) as u32,
                    method(high + 4),
                    address as u32 | super::evo_window::CA7E_APERTURE_PHYSICAL_PCI_COHERENT | 1,
                    method(control.0),
                    control.1,
                ],
                6,
            )
        }
        _ => return Err(error(step, ErrorDetail::UnsupportedConfiguration)),
    };
    Ok(ChannelPlan {
        slot,
        setup,
        setup_count,
    })
}

// source: nvdisp_pushbuf.rs:inc_method_hdr
const fn method(offset: u32) -> u32 {
    (1 << 18) | offset
}

#[cfg(test)]
mod tests;
