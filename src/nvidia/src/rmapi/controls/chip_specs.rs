use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::ProbedIdentity;

#[derive(Clone, Copy, Debug)]
pub(super) struct ChipSpecs {
    pub(super) name: &'static [u8],
    pub(super) short_name: &'static [u8],
    pub(super) pci_device_id: u16,
    pub(super) vram_mb: u32,
    pub(super) bus_width_bits: u32,
    pub(super) sm_count: u32,
    pub(super) max_threads_per_sm: u32,
    pub(super) cc_major: u32,
    pub(super) cc_minor: u32,
    pub(super) pcie_gen: u32,
    pub(super) pcie_lanes: u32,
    pub(super) uses_gsp: bool,
}

pub(super) fn chip_specs(identity: Option<ProbedIdentity>) -> ChipSpecs {
    let family = identity.map_or(ArchFamily::Blackwell2, |id| id.arch_family);
    match family {
        ArchFamily::Blackwell2 => ChipSpecs {
            name: b"NVIDIA GeForce RTX 5090\0",
            short_name: b"GB202-A\0",
            pci_device_id: 0x2b85,
            vram_mb: 32 * 1024,
            bus_width_bits: 512,
            sm_count: 170,
            max_threads_per_sm: 1536,
            cc_major: 12,
            cc_minor: 0,
            pcie_gen: 5,
            pcie_lanes: 16,
            uses_gsp: true,
        },
        ArchFamily::Volta => ChipSpecs {
            name: b"NVIDIA Tesla V100-SXM2-32GB\0",
            short_name: b"GV100\0",
            pci_device_id: 0x1db5,
            vram_mb: 32 * 1024,
            bus_width_bits: 4096,
            sm_count: 80,
            max_threads_per_sm: 2048,
            cc_major: 7,
            cc_minor: 0,
            pcie_gen: 3,
            pcie_lanes: 16,
            uses_gsp: false,
        },
        ArchFamily::Hopper => ChipSpecs {
            name: b"NVIDIA H100\0",
            short_name: b"GH100\0",
            pci_device_id: 0x2330,
            vram_mb: 80 * 1024,
            bus_width_bits: 5120,
            sm_count: 132,
            max_threads_per_sm: 2048,
            cc_major: 9,
            cc_minor: 0,
            pcie_gen: 5,
            pcie_lanes: 16,
            uses_gsp: true,
        },
        ArchFamily::Blackwell1 => ChipSpecs {
            name: b"NVIDIA B200\0",
            short_name: b"GB100\0",
            pci_device_id: 0x2901,
            vram_mb: 192 * 1024,
            bus_width_bits: 8192,
            sm_count: 160,
            max_threads_per_sm: 2048,
            cc_major: 10,
            cc_minor: 0,
            pcie_gen: 5,
            pcie_lanes: 16,
            uses_gsp: true,
        },
        ArchFamily::Ada => ChipSpecs {
            name: b"NVIDIA GeForce RTX 4090\0",
            short_name: b"AD102\0",
            pci_device_id: 0x2684,
            vram_mb: 24 * 1024,
            bus_width_bits: 384,
            sm_count: 128,
            max_threads_per_sm: 1536,
            cc_major: 8,
            cc_minor: 9,
            pcie_gen: 4,
            pcie_lanes: 16,
            uses_gsp: true,
        },
        ArchFamily::Ampere if identity.is_some_and(|id| id.boot_id.implementation == 0) => {
            // Linux nvdriver PR #654: GA100 (A100 PCIe 40GB HBM2e, cc 8.0, 108 SMs, 5120-bit)
            ChipSpecs {
                name: b"NVIDIA A100-PCIE-40GB\0",
                short_name: b"GA100\0",
                pci_device_id: 0x20f1,
                vram_mb: 40 * 1024,
                bus_width_bits: 5120,
                sm_count: 108,
                max_threads_per_sm: 2048,
                cc_major: 8,
                cc_minor: 0,
                pcie_gen: 4,
                pcie_lanes: 16,
                uses_gsp: true,
            }
        }
        ArchFamily::Ampere if identity.is_some_and(|id| id.boot_id.implementation == 4) => {
            // GA104, represented by the GeForce RTX 3070 (PCI 10de:2484): 8 GiB GDDR6, 256-bit,
            // 46 SMs, cc 8.6, PCIe 4.0 x16. Values are NVIDIA's public RTX 3070 specification and
            // CUDA compute-capability 8.6 table (1536 threads/SM) - not stock-driver REA. Other
            // GA104 SKUs (3070 Ti, 3060 Ti, RTX A4000) differ in SM count/VRAM; `ProbedIdentity`
            // carries no PCI device id yet, so this arm is only exact for the RTX 3070.
            ChipSpecs {
                name: b"NVIDIA GeForce RTX 3070\0",
                short_name: b"GA104\0",
                pci_device_id: 0x2484,
                vram_mb: 8 * 1024,
                bus_width_bits: 256,
                sm_count: 46,
                max_threads_per_sm: 1536,
                cc_major: 8,
                cc_minor: 6,
                pcie_gen: 4,
                pcie_lanes: 16,
                uses_gsp: true,
            }
        }
        ArchFamily::Ampere => ChipSpecs {
            name: b"NVIDIA GeForce RTX 3090\0",
            short_name: b"GA102\0",
            pci_device_id: 0x2204,
            vram_mb: 24 * 1024,
            bus_width_bits: 384,
            sm_count: 82,
            max_threads_per_sm: 1536,
            cc_major: 8,
            cc_minor: 6,
            pcie_gen: 4,
            pcie_lanes: 16,
            uses_gsp: true,
        },
        ArchFamily::Turing => ChipSpecs {
            name: b"NVIDIA GeForce RTX 2080 Ti\0",
            short_name: b"TU102\0",
            pci_device_id: 0x1e04,
            vram_mb: 11 * 1024,
            bus_width_bits: 352,
            sm_count: 68,
            max_threads_per_sm: 1024,
            cc_major: 7,
            cc_minor: 5,
            pcie_gen: 3,
            pcie_lanes: 16,
            uses_gsp: true,
        },
        ArchFamily::Pascal if identity.is_some_and(|id| id.boot_id.implementation == 4) => {
            // Linux nvdriver PR #809: GP104 (Tesla P4, cc 6.1, 20 SMs, 256-bit GDDR5)
            ChipSpecs {
                name: b"NVIDIA Tesla P4\0",
                short_name: b"GP104\0",
                pci_device_id: 0x1bb3,
                vram_mb: 8 * 1024,
                bus_width_bits: 256,
                sm_count: 20,
                max_threads_per_sm: 2048,
                cc_major: 6,
                cc_minor: 1,
                pcie_gen: 3,
                pcie_lanes: 16,
                uses_gsp: false,
            }
        }
        ArchFamily::Pascal => ChipSpecs {
            name: b"NVIDIA GeForce GTX 1080 Ti\0",
            short_name: b"GP102\0",
            pci_device_id: 0x1b06,
            vram_mb: 11 * 1024,
            bus_width_bits: 352,
            sm_count: 28,
            max_threads_per_sm: 2048,
            cc_major: 6,
            cc_minor: 1,
            pcie_gen: 3,
            pcie_lanes: 16,
            uses_gsp: false,
        },
        ArchFamily::Maxwell1 | ArchFamily::Maxwell2 => ChipSpecs {
            name: b"NVIDIA GeForce GTX 980 Ti\0",
            short_name: b"GM200\0",
            pci_device_id: 0x17c8,
            vram_mb: 6 * 1024,
            bus_width_bits: 384,
            sm_count: 22,
            max_threads_per_sm: 2048,
            cc_major: 5,
            cc_minor: 2,
            pcie_gen: 3,
            pcie_lanes: 16,
            uses_gsp: false,
        },
        ArchFamily::Rubin => ChipSpecs {
            name: b"NVIDIA Rubin GR100\0",
            short_name: b"GR100\0",
            pci_device_id: 0x3000,
            vram_mb: 256 * 1024,
            bus_width_bits: 8192,
            sm_count: 224,
            max_threads_per_sm: 2048,
            cc_major: 13,
            cc_minor: 0,
            pcie_gen: 6,
            pcie_lanes: 16,
            uses_gsp: true,
        },
    }
}

#[inline(always)]
pub(super) fn rd32(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]) // panic-audit: guarded(every caller length check before call)
}

#[inline(always)]
pub(super) fn wr32(buf: &mut [u8], off: usize, v: u32) {
    let b = v.to_le_bytes();
    buf[off] = b[0]; // panic-audit: guarded(every caller length check before call)
    buf[off + 1] = b[1]; // panic-audit: guarded(every caller length check before call)
    buf[off + 2] = b[2]; // panic-audit: guarded(every caller length check before call)
    buf[off + 3] = b[3]; // panic-audit: guarded(every caller length check before call)
}
