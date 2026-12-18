use crate::gpu::gsp_pointer_controls;
use crate::gpu::gsp_rpc::GspAbiVersion;
use crate::hw_gate::evaluate_gate5;
use crate::hw_gate::Gate5Inputs;
use crate::hw_gate::Gate5Stage;
use crate::hw_gate::GateDecision;

pub(super) const MAX_CLIENTS: usize = 128;

const MAX_OBJECTS: usize = 1024;

const MAX_DMA_MAPPINGS: usize = 256;

/// Default simulated GPU VA bump allocator base for `RM_MAP_MEMORY_DMA` (64 MiB aligned).
pub(super) const GPU_VA_BASE: u64 = 0x0000_0001_0000_0000;

/// Default reported VRAM size when identity is GB202 (RTX 5090 = 32 GiB).
const DEFAULT_VRAM_BYTES: u64 = 32u64 << 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct DmaMappingEntry {
    pub(super) in_use: bool,
    pub(super) h_client: u32,
    pub(super) h_memory: u32,
    pub(super) dma_offset: u64,
    pub(super) length: u64,
}

impl DmaMappingEntry {
    pub(super) const fn empty() -> Self {
        Self {
            in_use: false,
            h_client: 0,
            h_memory: 0,
            dma_offset: 0,
            length: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RmObjectEntry {
    pub(super) in_use: bool,
    pub(super) h_client: u32,
    pub(super) h_parent: u32,
    pub(super) h_object: u32,
    pub(super) class_id: u32,
}

impl RmObjectEntry {
    pub(super) const fn empty() -> Self {
        Self {
            in_use: false,
            h_client: 0,
            h_parent: 0,
            h_object: 0,
            class_id: 0,
        }
    }
}

/// Stateful `#![no_std]` RM client/object/DMA handle server for Windows escape dispatch.
pub struct RmServer {
    pub(super) next_client_handle: u32,
    pub(super) next_gpu_va: u64,
    pub(super) vram_total: u64,
    pub(super) vram_used: u64,
    pub(super) gpu_id: u32,
    pub(super) pci_device: u32,
    pci_function: u32,
    vram_probed: bool,
    pub(super) clients: [u32; MAX_CLIENTS],
    pub(super) objects: [RmObjectEntry; MAX_OBJECTS],
    pub(super) dma_mappings: [DmaMappingEntry; MAX_DMA_MAPPINGS],
    /// F2: operator gate state the KMD supplies before live GSP-RM
    /// forwarding of user escapes may occur. Deny-by-default (no opt-in)
    /// until set via [`RmServer::set_gsp_forward_gate_inputs`].
    gsp_forward_gate: Gate5Inputs,
}

impl RmServer {
    pub const fn new() -> Self {
        Self {
            next_client_handle: 0xC1D0_0001,
            next_gpu_va: GPU_VA_BASE,
            vram_total: DEFAULT_VRAM_BYTES,
            vram_used: 0,
            gpu_id: 0x0100,
            pci_device: 0,
            pci_function: 0,
            vram_probed: false,
            clients: [0; MAX_CLIENTS],
            objects: [RmObjectEntry::empty(); MAX_OBJECTS],
            dma_mappings: [DmaMappingEntry::empty(); MAX_DMA_MAPPINGS],
            gsp_forward_gate: Gate5Inputs {
                opt_in_present: false,
                lock_clear: false,
                previous_boot_abrupt: false,
                crash_acknowledged: false,
                completed_stage: 0,
                attempted_this_load: false,
                requested_stage: Gate5Stage::RmOnly,
            },
        }
    }

    /// Initializes a zero-filled `RmServer` in-place with zero stack allocation.
    pub fn init_zeroed(&mut self) {
        self.next_client_handle = 0xC1D0_0001;
        self.next_gpu_va = GPU_VA_BASE;
        self.vram_total = DEFAULT_VRAM_BYTES;
        self.vram_used = 0;
        self.gpu_id = 0x0100;
        self.pci_device = 0;
        self.pci_function = 0;
        self.vram_probed = false;
        self.gsp_forward_gate = Gate5Inputs {
            opt_in_present: false,
            lock_clear: false,
            previous_boot_abrupt: false,
            crash_acknowledged: false,
            completed_stage: 0,
            attempted_this_load: false,
            requested_stage: Gate5Stage::RmOnly,
        };
    }

    /// Supplies the KMD-owned operator gate state consulted before a
    /// user escape may be forwarded flat to live GSP-RM (F2). The core
    /// never advances gate progress itself; persistence stays KMD-owned.
    pub fn set_gsp_forward_gate_inputs(&mut self, inputs: Gate5Inputs) {
        self.gsp_forward_gate = inputs;
    }

    /// True only when the supplied gate inputs evaluate to Allow.
    /// Consulted by kernel live-forward sites (F2) before any
    /// user-originated control executes on GSP-RM.
    pub fn gsp_forward_gate_allows(&self) -> bool {
        evaluate_gate5(&self.gsp_forward_gate) == GateDecision::Allow
    }

    /// Admin-device live-forward consult (F2): the NvAdminDevice paths
    /// carry no client/object handles to validate, so the discipline
    /// is allowlist + hw_gate only, deny-by-default until the KMD
    /// supplies real gate inputs via
    /// [`RmServer::set_gsp_forward_gate_inputs`].
    pub fn admin_forward_allowed(&self, abi: GspAbiVersion, cmd: u32) -> bool {
        gsp_pointer_controls::forwards_flat(abi, cmd) && self.gsp_forward_gate_allows()
    }

    /// Ownership consult for kernel live-forward sites (F2): the
    /// caller-supplied `(h_client, h_object)` pair must name a live
    /// client and an object it owns. `h_client == 0` never validates.
    pub fn client_object_valid(&self, h_client: u32, h_object: u32) -> bool {
        self.has_client(h_client) && self.has_object(h_client, h_object)
    }

    /// Updates the reported adapter/GPU ID (e.g. `(pci_bus << 8)` = `0x0600` on Bus 6).
    pub fn set_gpu_id(&mut self, gpu_id: u32) {
        if gpu_id != 0 {
            self.gpu_id = gpu_id;
        }
    }

    pub const fn gpu_id(&self) -> u32 {
        self.gpu_id
    }

    /// Records the real PCI location (`IoGetDeviceProperty` bus / device / function) reported by
    /// `KMD_GET_PCI_LOCATION` and used for `gpu_id = bus << 8`. A zero bus keeps the previous `gpu_id`.
    pub fn set_pci_location(&mut self, bus: u32, device: u32, function: u32) {
        self.set_gpu_id((bus & 0xff) << 8);
        self.pci_device = device & 0x1f;
        self.pci_function = function & 0x7;
    }

    pub const fn pci_device(&self) -> u32 {
        self.pci_device
    }

    pub const fn pci_function(&self) -> u32 {
        self.pci_function
    }

    /// Records a VRAM total obtained from the hardware (BAR0 FB-size register or live GSP-RM) so
    /// `fill_umdriver_private_vram` can report it instead of the per-architecture default.
    pub fn set_probed_vram(&mut self, bytes: u64) {
        if bytes != 0 {
            self.vram_total = bytes;
            self.vram_probed = true;
        }
    }

    /// `Some(bytes)` once a hardware/GSP VRAM size has been recorded.
    pub const fn probed_vram(&self) -> Option<u64> {
        if self.vram_probed {
            Some(self.vram_total)
        } else {
            None
        }
    }

    /// Updates total usable VRAM reported by live GSP-RM `GspStaticConfigInfo::fb_length`.
    pub fn set_vram_total(&mut self, bytes: u64) {
        if bytes != 0 {
            self.vram_total = bytes;
        }
    }
}

impl Default for RmServer {
    fn default() -> Self {
        Self::new()
    }
}
