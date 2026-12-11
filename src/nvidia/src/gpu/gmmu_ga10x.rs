//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` Ampere (`GA10x`) GMMU v2 page-table
//! encoders/decoders, 5-level (`PDE3..PDE0 + PTE`) page-table builder over a
//! caller-provided fixed arena, software `walk()`/`lookup()`, and TLB invalidation
//! request descriptors.
//!
//! Zero MMIO writes, zero heap allocations, zero unchecked indexing.
//!
//! Reference headers (read-only clean-room provenance):
//! - `open-gpu-kernel-modules/kernel-open/nvidia-uvm/hwref/turing/tu102/dev_mmu.h`
//!   (`NV_MMU_VER2_PDE_*`, `NV_MMU_VER2_DUAL_PDE_*`, `NV_MMU_VER2_PTE_*`, lines 534-639)
//! - `open-gpu-kernel-modules/src/common/inc/swref/published/turing/tu102/dev_mmu.h`
//!   (`NV_MMU_PTE_KIND_*`, lines 96-118)
//! - `open-gpu-kernel-modules/src/common/inc/swref/published/ampere/ga100/dev_mmu.h`
//!   (`NV_MMU_PTE_KIND_*`, lines 96-98)
//! - `open-gpu-kernel-modules/kernel-open/nvidia-uvm/uvm_ampere_mmu.c`
//!   (5-level VA split `[48:47][46:38][37:29][28:21][20:16|20:12]`, lines 24-53)
//! - `open-gpu-kernel-modules/kernel-open/nvidia-uvm/uvm_turing_mmu.c`
//!   (Turing/Ampere MMU v2 PDE/PTE encoding & unmapped/sparse conventions, lines 36-350)
//! - `open-gpu-kernel-modules/kernel-open/nvidia-uvm/clc46f.h` & `uvm_turing_host.c`
//!   (`NVC46F_MEM_OP_A..D` host TLB invalidation methods, lines 119-181 / 241-401)
//! - `open-gpu-kernel-modules/src/common/inc/swref/published/maxwell/gm107/dev_fb.h`
//!   (`NV_PFB_PRI_MMU_INVALIDATE*`, lines 29-47)
//! - `linux-nouveau/drivers/gpu/drm/nouveau/nvkm/subdev/mmu/vmmtu102.c`
//!   (BAR0 VF VREG TLB flush `0xb830a0`/`0xb830a4`/`0xb830b0`, lines 26-51)

/// GA10x virtual address width (`49` bits, `[48:0]`; `uvm_ampere_mmu.c:27-31`).
pub const GA10X_VA_BITS: u8 = 49;
/// Exclusive upper bound on valid 49-bit GA10x GPU virtual addresses.
pub const GA10X_VA_LIMIT: u64 = 1u64 << GA10X_VA_BITS;

/// Small page size (`4 KiB`, `uvm_ampere_mmu.c:31,52`).
pub const PAGE_SIZE_4K: u64 = 4096;
/// Big page size (`64 KiB`, `uvm_ampere_mmu.c:31,52`).
pub const PAGE_SIZE_64K: u64 = 65536;
/// Huge page size at `PDE0` (`2 MiB`, `uvm_ampere_mmu.c:30,52`).
pub const PAGE_SIZE_2M: u64 = 2 * 1024 * 1024;

/// Number of `u64` words in a 4 KiB page-table allocation (`PDE2`, `PDE1`, `PDE0`, `PTE_4K`).
pub const TABLE_4K_WORDS: usize = 512;
/// Number of `u64` words in a 256 B `PTE_64K` page-table allocation (`32 * 8 B`).
pub const TABLE_64K_WORDS: usize = 32;
/// Number of `PDE3` entries (`VA[48:47]`, 2 bits).
pub const PDE3_ENTRY_COUNT: usize = 4;
/// Number of `PDE2` entries (`VA[46:38]`, 9 bits).
pub const PDE2_ENTRY_COUNT: usize = 512;
/// Number of `PDE1` entries (`VA[37:29]`, 9 bits).
pub const PDE1_ENTRY_COUNT: usize = 512;
/// Number of `PDE0` dual entries (`VA[28:21]`, 8 bits, 16 B each).
pub const PDE0_ENTRY_COUNT: usize = 256;
/// Number of `PTE_64K` entries (`VA[20:16]`, 5 bits).
pub const PTE_64K_ENTRY_COUNT: usize = 32;
/// Number of `PTE_4K` entries (`VA[20:12]`, 9 bits).
pub const PTE_4K_ENTRY_COUNT: usize = 512;

// ---------------------------------------------------------------------------
// NV_MMU_VER2_PTE bitfields (gp100/dev_mmu.h:120-157; Turing delta
// tu102/dev_mmu.h:116-118; word construction vmmgp100.c:488-495)
// ---------------------------------------------------------------------------
pub const PTE_VALID_BIT: u32 = 0; // 0:0
pub const PTE_APERTURE_SHIFT: u32 = 1; // 2:1
pub const PTE_APERTURE_MASK: u64 = 0x3;
pub const PTE_VOL_BIT: u32 = 3; // 3:3
pub const PTE_ENCRYPTED_BIT: u32 = 4; // 4:4
pub const PTE_PRIVILEGE_BIT: u32 = 5; // 5:5
pub const PTE_READ_ONLY_BIT: u32 = 6; // 6:6
pub const PTE_ATOMIC_DISABLE_BIT: u32 = 7; // 7:7
pub const PTE_ADDRESS_SHIFT: u32 = 12; // NV_MMU_VER2_PTE_ADDRESS_SHIFT = 0xc
pub const PTE_ADDRESS_FIELD_SHIFT: u32 = 8; // LSB of ADDRESS_SYS / ADDRESS_VID
pub const PTE_ADDRESS_SYS_MASK: u64 = (1u64 << 46) - 1; // 53:8 (46 bits)
pub const PTE_ADDRESS_VID_MASK: u64 = (1u64 << 25) - 1; // 32:8 (25 bits, PA[36:12])
pub const PTE_ADDRESS_VID_PEER_SHIFT: u32 = 33; // 35:33
pub const PTE_ADDRESS_VID_PEER_MASK: u64 = 0x7;
// Turing+ widens COMPTAGLINE to 20 bits (55:36, tu102/dev_mmu.h:117);
// Pascal is 18 bits (53:36, gp100/dev_mmu.h:149). This module targets
// GA10x, so the 20-bit width applies.
pub const PTE_COMPTAGLINE_SHIFT: u32 = 36; // 55:36 (20 bits)
pub const PTE_COMPTAGLINE_MASK: u64 = (1u64 << 20) - 1;
pub const PTE_KIND_SHIFT: u32 = 56; // 63:56 (8 bits)
pub const PTE_KIND_MASK: u64 = 0xff;

/// Maximum 37-bit VRAM physical address representable directly in `ADDRESS_VID` (`32:8`).
pub const VID_PA_37_LIMIT: u64 = 1u64 << 37;
/// Maximum 58-bit system physical address representable in `ADDRESS_SYS` (`53:8`).
pub const SYS_PA_58_LIMIT: u64 = 1u64 << 58;

// PTE kind values from the v1-format enum (tu102/dev_mmu.h:96-112); NVIDIA's
// own UVM writes GENERIC_MEMORY into VER2 PTE KIND 63:56
// (uvm_turing_mmu.c:313-314). VER2 adds compressed kinds (e.g. C32/C64 at
// gp100/dev_mmu.h:152-155) that need GSP-RM compbits: UNVERIFIED here.
pub const PTE_KIND_PITCH: u8 = 0x00;
pub const PTE_KIND_Z16: u8 = 0x01;
pub const PTE_KIND_S8: u8 = 0x02;
pub const PTE_KIND_S8Z24: u8 = 0x03;
pub const PTE_KIND_ZF32_X24S8: u8 = 0x04;
pub const PTE_KIND_Z24S8: u8 = 0x05;
pub const PTE_KIND_GENERIC_MEMORY: u8 = 0x06;
pub const PTE_KIND_INVALID: u8 = 0x07;
pub const PTE_KIND_GENERIC_MEMORY_COMPRESSIBLE: u8 = 0x08;
pub const PTE_KIND_GENERIC_MEMORY_COMPRESSIBLE_DISABLE_PLC: u8 = 0x09;
pub const PTE_KIND_SMSKED_MESSAGE: u8 = 0x0F;

// ---------------------------------------------------------------------------
// NV_MMU_VER2_PDE (gp100/dev_mmu.h:113-119) & NV_MMU_VER2_DUAL_PDE
// (gp100/dev_mmu.h:98-112) bitfields; per-half word construction and
// host-table VOL follow gp100_vmm_pde (vmmgp100.c:237-252)
// ---------------------------------------------------------------------------
pub const PDE_IS_PTE_BIT: u32 = 0; // 0:0 (0 = PDE, 1 = PTE)
pub const PDE_APERTURE_SHIFT: u32 = 1; // 2:1
pub const PDE_APERTURE_MASK: u64 = 0x3;
pub const PDE_VOL_BIT: u32 = 3; // 3:3
                                // Bit 5: VER2 headers leave it unnamed. Nouveau sets it as PRIV on
                                // leaf-invalid entries (VALID_FALSE + PRIV = ignore SPTEs,
                                // vmmgp100.c:200-203) and never sets it on directory PDEs. Rubin defines
                                // this bit as NO_ATS (gr100/dev_mmu.h:134,161) — out of scope for GA10x,
                                // so the GA10x name is PRIV, never NO_ATS.
pub const PDE_PRIV_BIT: u32 = 5; // 5:5
pub const PDE_ADDRESS_SHIFT: u32 = 12; // 4 KiB-aligned single PDE / small half
pub const PDE_ADDRESS_FIELD_SHIFT: u32 = 8; // 53:8 sys / 32:8 vid
pub const PDE_ADDRESS_SYS_MASK: u64 = (1u64 << 46) - 1;
pub const PDE_ADDRESS_VID_MASK: u64 = (1u64 << 25) - 1;

pub const DUAL_PDE_BIG_ADDRESS_SHIFT: u32 = 8; // NV_MMU_VER2_DUAL_PDE_ADDRESS_BIG_SHIFT
pub const DUAL_PDE_BIG_FIELD_SHIFT: u32 = 4; // 53:4 sys / 32:4 vid
pub const DUAL_PDE_BIG_SYS_MASK: u64 = (1u64 << 50) - 1;
pub const DUAL_PDE_BIG_VID_MASK: u64 = (1u64 << 29) - 1;

// ---------------------------------------------------------------------------
// TLB invalidation register & host method constants
// ---------------------------------------------------------------------------
/// Legacy PRI MMU TLB PDB register (`gm107/dev_fb.h:29`).
pub const NV_PFB_PRI_MMU_INVALIDATE_PDB: u32 = 0x0010_0cb8;
/// Legacy PRI MMU TLB upper PDB register (`vmmgp100.c:569`).
pub const NV_PFB_PRI_MMU_INVALIDATE_PDB_HI: u32 = 0x0010_0cec;
/// Legacy PRI MMU TLB trigger register (`gm107/dev_fb.h:35`).
pub const NV_PFB_PRI_MMU_INVALIDATE: u32 = 0x0010_0cbc;

/// Turing/Ampere BAR0 VF VREG TLB PDB low/high/trigger registers (`vmmtu102.c:39-43`).
pub const NV_VF_MMU_INVALIDATE_PDB_LO: u32 = 0x00b8_30a0;
pub const NV_VF_MMU_INVALIDATE_PDB_HI: u32 = 0x00b8_30a4;
pub const NV_VF_MMU_INVALIDATE_TRIGGER: u32 = 0x00b8_30b0;

/// Host GPFIFO TLB invalidation methods (`clc46f.h:119-181`).
pub const NVC46F_MEM_OP_A: u32 = 0x0000_0028;
pub const NVC46F_MEM_OP_B: u32 = 0x0000_002c;
pub const NVC46F_MEM_OP_C: u32 = 0x0000_0030;
pub const NVC46F_MEM_OP_D: u32 = 0x0000_0034;
pub const NVC46F_MEM_OP_D_OP_MMU_TLB_INVALIDATE: u32 = 0x09;
pub const NVC46F_MEM_OP_D_OP_MMU_TLB_INVALIDATE_TARGETED: u32 = 0x0a;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GmmuError {
    InvalidArgument,
    Alignment,
    AddressOutOfRange,
    InvalidPeerId,
    InvalidComptagline,
    InvalidFlags,
    BitConflict,
    InvalidEntry,
    Overlap,
    ArenaExhausted,
    WriteBufferTooSmall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageSize {
    K4,
    K64,
    M2,
}

impl PageSize {
    pub const fn bytes(self) -> u64 {
        match self {
            Self::K4 => PAGE_SIZE_4K,
            Self::K64 => PAGE_SIZE_64K,
            Self::M2 => PAGE_SIZE_2M,
        }
    }

    pub const fn shift(self) -> u32 {
        match self {
            Self::K4 => 12,
            Self::K64 => 16,
            Self::M2 => 21,
        }
    }

    pub const fn align_mask(self) -> u64 {
        self.bytes() - 1
    }
}

/// Leaf PTE aperture (`NV_MMU_VER2_PTE_APERTURE_*`, `gp100/dev_mmu.h:123`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PteAperture {
    Video,
    Peer(u8),
    SystemCoherent,
    SystemNonCoherent,
}

impl PteAperture {
    pub const fn encode_bits(self) -> Result<u64, GmmuError> {
        match self {
            Self::Video => Ok(0),
            Self::Peer(id) => {
                if id > 7 {
                    Err(GmmuError::InvalidPeerId)
                } else {
                    Ok(1)
                }
            }
            Self::SystemCoherent => Ok(2),
            Self::SystemNonCoherent => Ok(3),
        }
    }
}

/// PDE aperture (`NV_MMU_VER2_PDE_APERTURE`, `gp100/dev_mmu.h:115`; dual halves
/// `NV_MMU_VER2_DUAL_PDE_APERTURE_BIG/SMALL`, `gp100/dev_mmu.h:98,105`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PdeAperture {
    Invalid,
    Video,
    SystemCoherent,
    SystemNonCoherent,
}

impl PdeAperture {
    pub const fn encode_bits(self) -> u64 {
        match self {
            Self::Invalid => 0,
            Self::Video => 1,
            Self::SystemCoherent => 2,
            Self::SystemNonCoherent => 3,
        }
    }

    pub const fn from_bits(bits: u64) -> Self {
        match bits & PDE_APERTURE_MASK {
            0 => Self::Invalid,
            1 => Self::Video,
            2 => Self::SystemCoherent,
            _ => Self::SystemNonCoherent,
        }
    }

    pub const fn to_pte_aperture(self) -> Option<PteAperture> {
        match self {
            Self::Invalid => None,
            Self::Video => Some(PteAperture::Video),
            Self::SystemCoherent => Some(PteAperture::SystemCoherent),
            Self::SystemNonCoherent => Some(PteAperture::SystemNonCoherent),
        }
    }
}

/// GA10x MMU v2 leaf PTE (`NV_MMU_VER2_PTE`, `gp100/dev_mmu.h:120-157`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PteV2 {
    pub valid: bool,
    pub aperture: PteAperture,
    pub cache_volatile: bool,
    pub encrypted: bool,
    pub privileged: bool,
    pub read_only: bool,
    pub atomic_disable: bool,
    pub address: u64,
    pub comptagline: u32,
    pub kind: u8,
}

impl PteV2 {
    /// Standard unmapped PTE (`VALID=0, VOL=0, PRIV=1`; `uvm_turing_mmu.c:236-238`).
    pub const fn unmapped_sentinel() -> u64 {
        1u64 << PTE_PRIVILEGE_BIT
    }

    /// Standard sparse PTE (`VALID=0, VOL=1`; `uvm_turing_mmu.c:331-332`).
    pub const fn sparse_sentinel() -> u64 {
        1u64 << PTE_VOL_BIT
    }
}

/// Encodes a GA10x MMU v2 leaf PTE (`gp100/dev_mmu.h:120-157`).
pub fn encode_pte_v2(pte: PteV2, page_size: PageSize) -> Result<u64, GmmuError> {
    if (pte.address & page_size.align_mask()) != 0 {
        return Err(GmmuError::Alignment);
    }
    if u64::from(pte.comptagline) > PTE_COMPTAGLINE_MASK {
        return Err(GmmuError::InvalidComptagline);
    }

    let ap_bits = pte.aperture.encode_bits()?;
    let addr_bits = match pte.aperture {
        PteAperture::Video | PteAperture::Peer(_) => {
            if pte.address >= VID_PA_37_LIMIT {
                return Err(GmmuError::AddressOutOfRange);
            }
            let pfn = (pte.address >> PTE_ADDRESS_SHIFT) & PTE_ADDRESS_VID_MASK;
            let peer = match pte.aperture {
                PteAperture::Peer(id) => u64::from(id) & PTE_ADDRESS_VID_PEER_MASK,
                _ => 0,
            };
            (pfn << PTE_ADDRESS_FIELD_SHIFT)
                | (peer << PTE_ADDRESS_VID_PEER_SHIFT)
                | (u64::from(pte.comptagline) << PTE_COMPTAGLINE_SHIFT)
        }
        PteAperture::SystemCoherent | PteAperture::SystemNonCoherent => {
            if pte.comptagline != 0 {
                return Err(GmmuError::InvalidFlags);
            }
            if pte.address >= SYS_PA_58_LIMIT {
                return Err(GmmuError::AddressOutOfRange);
            }
            let pfn = (pte.address >> PTE_ADDRESS_SHIFT) & PTE_ADDRESS_SYS_MASK;
            pfn << PTE_ADDRESS_FIELD_SHIFT
        }
    };

    let raw = (u64::from(pte.valid) << PTE_VALID_BIT)
        | (ap_bits << PTE_APERTURE_SHIFT)
        | (u64::from(pte.cache_volatile) << PTE_VOL_BIT)
        | (u64::from(pte.encrypted) << PTE_ENCRYPTED_BIT)
        | (u64::from(pte.privileged) << PTE_PRIVILEGE_BIT)
        | (u64::from(pte.read_only) << PTE_READ_ONLY_BIT)
        | (u64::from(pte.atomic_disable) << PTE_ATOMIC_DISABLE_BIT)
        | addr_bits
        | (u64::from(pte.kind) << PTE_KIND_SHIFT);
    Ok(raw)
}

/// Decodes a 64-bit GA10x MMU v2 leaf PTE (`gp100/dev_mmu.h:120-157`).
pub fn decode_pte_v2(raw: u64) -> PteV2 {
    let valid = (raw & (1u64 << PTE_VALID_BIT)) != 0;
    let ap_bits = (raw >> PTE_APERTURE_SHIFT) & PTE_APERTURE_MASK;
    let peer_id = ((raw >> PTE_ADDRESS_VID_PEER_SHIFT) & PTE_ADDRESS_VID_PEER_MASK) as u8;
    let aperture = match ap_bits {
        0 => PteAperture::Video,
        1 => PteAperture::Peer(peer_id),
        2 => PteAperture::SystemCoherent,
        _ => PteAperture::SystemNonCoherent,
    };

    let (address, comptagline) = match aperture {
        PteAperture::Video | PteAperture::Peer(_) => {
            let pfn = (raw >> PTE_ADDRESS_FIELD_SHIFT) & PTE_ADDRESS_VID_MASK;
            let ctag = ((raw >> PTE_COMPTAGLINE_SHIFT) & PTE_COMPTAGLINE_MASK) as u32;
            (pfn << PTE_ADDRESS_SHIFT, ctag)
        }
        PteAperture::SystemCoherent | PteAperture::SystemNonCoherent => {
            let pfn = (raw >> PTE_ADDRESS_FIELD_SHIFT) & PTE_ADDRESS_SYS_MASK;
            (pfn << PTE_ADDRESS_SHIFT, 0)
        }
    };

    PteV2 {
        valid,
        aperture,
        cache_volatile: (raw & (1u64 << PTE_VOL_BIT)) != 0,
        encrypted: (raw & (1u64 << PTE_ENCRYPTED_BIT)) != 0,
        privileged: (raw & (1u64 << PTE_PRIVILEGE_BIT)) != 0,
        read_only: (raw & (1u64 << PTE_READ_ONLY_BIT)) != 0,
        atomic_disable: (raw & (1u64 << PTE_ATOMIC_DISABLE_BIT)) != 0,
        address,
        comptagline,
        kind: ((raw >> PTE_KIND_SHIFT) & PTE_KIND_MASK) as u8,
    }
}

/// Single 8-byte PDE for `PDE3`, `PDE2`, or `PDE1` (`NV_MMU_VER2_PDE`,
/// `gp100/dev_mmu.h:113-119`; host tables carry VOL, `vmmgp100.c:237-252`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SinglePdeV2 {
    pub aperture: PdeAperture,
    pub volatile_bit: bool,
    /// Bit 5: PRIV leaf-ignore marker per nouveau (`vmmgp100.c:200-203`);
    /// never set by the builder (reserved on directory PDEs).
    pub priv_bit: bool,
    pub address: u64,
}

pub fn encode_single_pde_v2(pde: SinglePdeV2) -> Result<u64, GmmuError> {
    if (pde.address & (PAGE_SIZE_4K - 1)) != 0 {
        return Err(GmmuError::Alignment);
    }
    let addr_bits = match pde.aperture {
        PdeAperture::Invalid => {
            if pde.address != 0 {
                return Err(GmmuError::AddressOutOfRange);
            }
            0
        }
        PdeAperture::Video => {
            if pde.address >= VID_PA_37_LIMIT {
                return Err(GmmuError::AddressOutOfRange);
            }
            ((pde.address >> PDE_ADDRESS_SHIFT) & PDE_ADDRESS_VID_MASK) << PDE_ADDRESS_FIELD_SHIFT
        }
        PdeAperture::SystemCoherent | PdeAperture::SystemNonCoherent => {
            if pde.address >= SYS_PA_58_LIMIT {
                return Err(GmmuError::AddressOutOfRange);
            }
            ((pde.address >> PDE_ADDRESS_SHIFT) & PDE_ADDRESS_SYS_MASK) << PDE_ADDRESS_FIELD_SHIFT
        }
    };

    Ok((pde.aperture.encode_bits() << PDE_APERTURE_SHIFT)
        | (u64::from(pde.volatile_bit) << PDE_VOL_BIT)
        | (u64::from(pde.priv_bit) << PDE_PRIV_BIT)
        | addr_bits)
}

pub fn decode_single_pde_v2(raw: u64) -> Result<SinglePdeV2, GmmuError> {
    if (raw & (1u64 << PDE_IS_PTE_BIT)) != 0 {
        return Err(GmmuError::InvalidEntry);
    }
    let aperture = PdeAperture::from_bits(raw >> PDE_APERTURE_SHIFT);
    let address = match aperture {
        PdeAperture::Invalid => 0,
        PdeAperture::Video => {
            ((raw >> PDE_ADDRESS_FIELD_SHIFT) & PDE_ADDRESS_VID_MASK) << PDE_ADDRESS_SHIFT
        }
        PdeAperture::SystemCoherent | PdeAperture::SystemNonCoherent => {
            ((raw >> PDE_ADDRESS_FIELD_SHIFT) & PDE_ADDRESS_SYS_MASK) << PDE_ADDRESS_SHIFT
        }
    };
    Ok(SinglePdeV2 {
        aperture,
        volatile_bit: (raw & (1u64 << PDE_VOL_BIT)) != 0,
        priv_bit: (raw & (1u64 << PDE_PRIV_BIT)) != 0,
        address,
    })
}

/// One half of a 16-byte dual `PDE0` (`big` = 64 KiB PT, `small` = 4 KiB PT).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DualPdeHalf {
    pub aperture: PdeAperture,
    pub volatile_bit: bool,
    pub address: u64,
}

impl DualPdeHalf {
    pub const fn invalid() -> Self {
        Self {
            aperture: PdeAperture::Invalid,
            volatile_bit: false,
            address: 0,
        }
    }
}

/// 16-byte dual `PDE0` (`NV_MMU_VER2_DUAL_PDE`, `gp100/dev_mmu.h:98-112`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DualPdeV2 {
    pub big: DualPdeHalf,
    pub small: DualPdeHalf,
    /// Bit 5 of the big half: PRIV leaf-ignore marker per nouveau
    /// (`vmmgp100.c:200-203`); never set by the builder.
    pub priv_bit: bool,
}

/// Contents of a 16-byte `PDE0` slot: either a dual PDE or a 2 MiB huge-page PTE.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pde0Entry {
    Dual(DualPdeV2),
    Huge2MPte(PteV2),
}

pub fn encode_dual_pde_v2(pde: DualPdeV2) -> Result<[u64; 2], GmmuError> {
    if (pde.big.address & 0xff) != 0 {
        return Err(GmmuError::Alignment);
    }
    if (pde.small.address & (PAGE_SIZE_4K - 1)) != 0 {
        return Err(GmmuError::Alignment);
    }
    // Bit 5 sits inside `ADDRESS_BIG` (`pa >> 8 << 4`, so table PA bit 9
    // lands on word bit 5). Reject setting `priv_bit` when the address
    // already occupies the bit: the two meanings cannot coexist.
    // Reject setting `priv_bit` if `big.address` has bit 9 (`0x200`) set.
    if pde.priv_bit && pde.big.aperture != PdeAperture::Invalid && (pde.big.address & 0x200) != 0 {
        return Err(GmmuError::BitConflict);
    }

    let big_addr_bits = match pde.big.aperture {
        PdeAperture::Invalid => {
            if pde.big.address != 0 {
                return Err(GmmuError::AddressOutOfRange);
            }
            0
        }
        PdeAperture::Video => {
            if pde.big.address >= VID_PA_37_LIMIT {
                return Err(GmmuError::AddressOutOfRange);
            }
            ((pde.big.address >> DUAL_PDE_BIG_ADDRESS_SHIFT) & DUAL_PDE_BIG_VID_MASK)
                << DUAL_PDE_BIG_FIELD_SHIFT
        }
        PdeAperture::SystemCoherent | PdeAperture::SystemNonCoherent => {
            if pde.big.address >= SYS_PA_58_LIMIT {
                return Err(GmmuError::AddressOutOfRange);
            }
            ((pde.big.address >> DUAL_PDE_BIG_ADDRESS_SHIFT) & DUAL_PDE_BIG_SYS_MASK)
                << DUAL_PDE_BIG_FIELD_SHIFT
        }
    };

    let small_addr_bits = match pde.small.aperture {
        PdeAperture::Invalid => {
            if pde.small.address != 0 {
                return Err(GmmuError::AddressOutOfRange);
            }
            0
        }
        PdeAperture::Video => {
            if pde.small.address >= VID_PA_37_LIMIT {
                return Err(GmmuError::AddressOutOfRange);
            }
            ((pde.small.address >> PDE_ADDRESS_SHIFT) & PDE_ADDRESS_VID_MASK)
                << PDE_ADDRESS_FIELD_SHIFT
        }
        PdeAperture::SystemCoherent | PdeAperture::SystemNonCoherent => {
            if pde.small.address >= SYS_PA_58_LIMIT {
                return Err(GmmuError::AddressOutOfRange);
            }
            ((pde.small.address >> PDE_ADDRESS_SHIFT) & PDE_ADDRESS_SYS_MASK)
                << PDE_ADDRESS_FIELD_SHIFT
        }
    };

    let lo = (pde.big.aperture.encode_bits() << PDE_APERTURE_SHIFT)
        | (u64::from(pde.big.volatile_bit) << PDE_VOL_BIT)
        | (u64::from(pde.priv_bit) << PDE_PRIV_BIT)
        | big_addr_bits;

    let hi = (pde.small.aperture.encode_bits() << PDE_APERTURE_SHIFT)
        | (u64::from(pde.small.volatile_bit) << PDE_VOL_BIT)
        | small_addr_bits;

    Ok([lo, hi])
}

pub fn decode_dual_pde_v2(words: [u64; 2]) -> Result<DualPdeV2, GmmuError> {
    let [lo, hi] = words;
    if (lo & (1u64 << PDE_IS_PTE_BIT)) != 0 {
        return Err(GmmuError::InvalidEntry);
    }

    let big_ap = PdeAperture::from_bits(lo >> PDE_APERTURE_SHIFT);
    let small_ap = PdeAperture::from_bits(hi >> PDE_APERTURE_SHIFT);

    let big_addr = match big_ap {
        PdeAperture::Invalid => 0,
        PdeAperture::Video => {
            ((lo >> DUAL_PDE_BIG_FIELD_SHIFT) & DUAL_PDE_BIG_VID_MASK) << DUAL_PDE_BIG_ADDRESS_SHIFT
        }
        PdeAperture::SystemCoherent | PdeAperture::SystemNonCoherent => {
            ((lo >> DUAL_PDE_BIG_FIELD_SHIFT) & DUAL_PDE_BIG_SYS_MASK) << DUAL_PDE_BIG_ADDRESS_SHIFT
        }
    };

    let small_addr = match small_ap {
        PdeAperture::Invalid => 0,
        PdeAperture::Video => {
            ((hi >> PDE_ADDRESS_FIELD_SHIFT) & PDE_ADDRESS_VID_MASK) << PDE_ADDRESS_SHIFT
        }
        PdeAperture::SystemCoherent | PdeAperture::SystemNonCoherent => {
            ((hi >> PDE_ADDRESS_FIELD_SHIFT) & PDE_ADDRESS_SYS_MASK) << PDE_ADDRESS_SHIFT
        }
    };

    let priv_bit = if big_ap == PdeAperture::Invalid {
        (lo & (1u64 << PDE_PRIV_BIT)) != 0
    } else {
        // When `big` is valid and 4 KiB-aligned, bit 5 reflects PRIV.
        (big_addr & 0xfff) == 0 && (lo & (1u64 << PDE_PRIV_BIT)) != 0
    };

    Ok(DualPdeV2 {
        big: DualPdeHalf {
            aperture: big_ap,
            volatile_bit: (lo & (1u64 << PDE_VOL_BIT)) != 0,
            address: big_addr,
        },
        small: DualPdeHalf {
            aperture: small_ap,
            volatile_bit: (hi & (1u64 << PDE_VOL_BIT)) != 0,
            address: small_addr,
        },
        priv_bit,
    })
}

pub fn encode_pde0_v2(entry: Pde0Entry) -> Result<[u64; 2], GmmuError> {
    match entry {
        Pde0Entry::Dual(dual) => encode_dual_pde_v2(dual),
        Pde0Entry::Huge2MPte(pte) => {
            if !pte.valid {
                return Err(GmmuError::InvalidEntry);
            }
            let lo = encode_pte_v2(pte, PageSize::M2)?;
            Ok([lo, 0])
        }
    }
}

pub fn decode_pde0_v2(words: [u64; 2]) -> Result<Pde0Entry, GmmuError> {
    if (words[0] & (1u64 << PDE_IS_PTE_BIT)) != 0 {
        Ok(Pde0Entry::Huge2MPte(decode_pte_v2(words[0])))
    } else {
        Ok(Pde0Entry::Dual(decode_dual_pde_v2(words)?))
    }
}

// ---------------------------------------------------------------------------
// 5-level VA indexing (uvm_ampere_mmu.c:26-31)
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VaIndices {
    pub pde3: usize,    // bits 48:47 (0..4)
    pub pde2: usize,    // bits 46:38 (0..512)
    pub pde1: usize,    // bits 37:29 (0..512)
    pub pde0: usize,    // bits 28:21 (0..256)
    pub pte_64k: usize, // bits 20:16 (0..32)
    pub pte_4k: usize,  // bits 20:12 (0..512)
}

pub const fn va_indices_ga10x(va: u64) -> Result<VaIndices, GmmuError> {
    if va >= GA10X_VA_LIMIT {
        return Err(GmmuError::AddressOutOfRange);
    }
    Ok(VaIndices {
        pde3: ((va >> 47) & 0x3) as usize,
        pde2: ((va >> 38) & 0x1ff) as usize,
        pde1: ((va >> 29) & 0x1ff) as usize,
        pde0: ((va >> 21) & 0xff) as usize,
        pte_64k: ((va >> 16) & 0x1f) as usize,
        pte_4k: ((va >> 12) & 0x1ff) as usize,
    })
}

// ---------------------------------------------------------------------------
// Bounded PageTableBuilder over caller-provided fixed arena
// ---------------------------------------------------------------------------
/// One 8-byte page-table write descriptor returned to KMD/GSP.
/// `offset` is the byte offset from the arena's `base_pa`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EntryWrite {
    pub offset: u64,
    pub value: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MmuLevel {
    Pde3,
    Pde2,
    Pde1,
    Pde0,
    Pte64k,
    Pte4k,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MappedPage {
    pub page_size: PageSize,
    pub pte_raw: u64,
    pub pte: PteV2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WalkLeaf {
    Mapped(MappedPage),
    Unmapped { stopped_at: MmuLevel },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PageWalk {
    pub va: u64,
    pub indices: VaIndices,
    pub pde3_raw: u64,
    pub pde2_raw: Option<u64>,
    pub pde1_raw: Option<u64>,
    pub pde0_raw: Option<[u64; 2]>,
    pub leaf: WalkLeaf,
}

/// Attributes for mapping a virtual range via [`PageTableBuilder::map_range`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapAttr {
    pub aperture: PteAperture,
    pub page_size: PageSize,
    pub cache_volatile: bool,
    pub encrypted: bool,
    pub privileged: bool,
    pub read_only: bool,
    pub atomic_disable: bool,
    pub comptagline: u32,
    pub kind: u8,
}

impl MapAttr {
    pub const fn default_vram(page_size: PageSize) -> Self {
        Self {
            aperture: PteAperture::Video,
            page_size,
            cache_volatile: false,
            encrypted: false,
            privileged: false,
            read_only: false,
            atomic_disable: true,
            comptagline: 0,
            kind: PTE_KIND_GENERIC_MEMORY,
        }
    }
}

/// Bounded 5-level GA10x page-table builder over a caller-provided `u64` arena.
pub struct PageTableBuilder<'a> {
    arena: &'a mut [u64],
    arena_base_pa: u64,
    table_aperture: PdeAperture,
    next_page_4k: usize,
    total_pages_4k: usize,
    slab_64k_word_base: Option<usize>,
    slab_64k_used_mask: u16,
}

impl<'a> PageTableBuilder<'a> {
    /// Creates a builder over `arena`, zeroing the root `PDE3` table (first 4 KiB).
    /// `arena.len()` must be at least `TABLE_4K_WORDS` (512 `u64`s = 4 KiB).
    pub fn new(
        arena: &'a mut [u64],
        arena_base_pa: u64,
        table_aperture: PdeAperture,
    ) -> Result<Self, GmmuError> {
        if table_aperture == PdeAperture::Invalid {
            return Err(GmmuError::InvalidArgument);
        }
        if (arena_base_pa & (PAGE_SIZE_4K - 1)) != 0 {
            return Err(GmmuError::Alignment);
        }
        let total_pages_4k = arena.len() / TABLE_4K_WORDS;
        if total_pages_4k == 0 {
            return Err(GmmuError::ArenaExhausted);
        }
        // Validate that the entire arena PA span fits the table aperture.
        let arena_bytes = (total_pages_4k as u64)
            .checked_mul(PAGE_SIZE_4K)
            .ok_or(GmmuError::AddressOutOfRange)?;
        let end_pa = arena_base_pa
            .checked_add(arena_bytes)
            .ok_or(GmmuError::AddressOutOfRange)?;
        match table_aperture {
            PdeAperture::Video if end_pa > VID_PA_37_LIMIT => {
                return Err(GmmuError::AddressOutOfRange);
            }
            PdeAperture::SystemCoherent | PdeAperture::SystemNonCoherent
                if end_pa > SYS_PA_58_LIMIT =>
            {
                return Err(GmmuError::AddressOutOfRange);
            }
            _ => {}
        }

        // Zero the root PDE3 page (512 words) in-place.
        if let Some(root) = arena.get_mut(..TABLE_4K_WORDS) {
            root.fill(0);
        } else {
            return Err(GmmuError::ArenaExhausted);
        }

        Ok(Self {
            arena,
            arena_base_pa,
            table_aperture,
            next_page_4k: 1, // Page 0 is root PDE3.
            total_pages_4k,
            slab_64k_word_base: None,
            slab_64k_used_mask: 0,
        })
    }

    pub const fn root_pdb_pa(&self) -> u64 {
        self.arena_base_pa
    }

    pub const fn table_aperture(&self) -> PdeAperture {
        self.table_aperture
    }

    pub const fn allocated_4k_pages(&self) -> usize {
        self.next_page_4k
    }

    pub const fn capacity_4k_pages(&self) -> usize {
        self.total_pages_4k
    }

    fn read_word(&self, word_idx: usize) -> Result<u64, GmmuError> {
        self.arena
            .get(word_idx)
            .copied()
            .ok_or(GmmuError::ArenaExhausted)
    }

    fn write_word_recorded(
        &mut self,
        word_idx: usize,
        value: u64,
        out: &mut [EntryWrite],
        written: &mut usize,
    ) -> Result<(), GmmuError> {
        let slot = out
            .get_mut(*written)
            .ok_or(GmmuError::WriteBufferTooSmall)?;
        let cell = self
            .arena
            .get_mut(word_idx)
            .ok_or(GmmuError::ArenaExhausted)?;
        *cell = value;
        *slot = EntryWrite {
            offset: (word_idx as u64) * 8,
            value,
        };
        *written += 1;
        Ok(())
    }

    fn alloc_4k_page(&mut self) -> Result<(usize, u64), GmmuError> {
        if self.next_page_4k >= self.total_pages_4k {
            return Err(GmmuError::ArenaExhausted);
        }
        let word_base = self.next_page_4k * TABLE_4K_WORDS;
        let pa = self
            .arena_base_pa
            .checked_add((word_base as u64) * 8)
            .ok_or(GmmuError::AddressOutOfRange)?;
        let slice = self
            .arena
            .get_mut(word_base..word_base + TABLE_4K_WORDS)
            .ok_or(GmmuError::ArenaExhausted)?;
        slice.fill(0);
        self.next_page_4k += 1;
        Ok((word_base, pa))
    }

    fn alloc_64k_table(&mut self) -> Result<(usize, u64), GmmuError> {
        let (slab_base, slot_idx) = match self.slab_64k_word_base {
            Some(base) if self.slab_64k_used_mask != u16::MAX => {
                let mut free_idx = 0usize;
                while free_idx < 16 {
                    if (self.slab_64k_used_mask & (1u16 << free_idx)) == 0 {
                        break;
                    }
                    free_idx += 1;
                }
                (base, free_idx)
            }
            _ => {
                let (base, _pa) = self.alloc_4k_page()?;
                self.slab_64k_word_base = Some(base);
                self.slab_64k_used_mask = 0;
                (base, 0usize)
            }
        };
        let word_base = slab_base + slot_idx * TABLE_64K_WORDS;
        let pa = self
            .arena_base_pa
            .checked_add((word_base as u64) * 8)
            .ok_or(GmmuError::AddressOutOfRange)?;
        let slice = self
            .arena
            .get_mut(word_base..word_base + TABLE_64K_WORDS)
            .ok_or(GmmuError::ArenaExhausted)?;
        slice.fill(0);
        self.slab_64k_used_mask |= 1u16 << slot_idx;
        Ok((word_base, pa))
    }

    fn pa_to_word_base(&self, pa: u64) -> Result<usize, GmmuError> {
        if pa < self.arena_base_pa || (pa & 0xff) != 0 {
            return Err(GmmuError::InvalidEntry);
        }
        let byte_off = pa - self.arena_base_pa;
        let word_idx = usize::try_from(byte_off / 8).map_err(|_| GmmuError::AddressOutOfRange)?;
        if word_idx >= self.arena.len() {
            return Err(GmmuError::InvalidEntry);
        }
        Ok(word_idx)
    }

    fn dry_run_map_check(
        &self,
        va_start: u64,
        pa_start: u64,
        size: u64,
        attr: MapAttr,
        out_cap: usize,
    ) -> Result<(), GmmuError> {
        if size == 0 {
            return Err(GmmuError::InvalidArgument);
        }
        let ps_bytes = attr.page_size.bytes();
        let mask = attr.page_size.align_mask();
        if (va_start & mask) != 0 || (pa_start & mask) != 0 || (size & mask) != 0 {
            return Err(GmmuError::Alignment);
        }
        let va_end = va_start
            .checked_add(size)
            .ok_or(GmmuError::AddressOutOfRange)?;
        if va_end > GA10X_VA_LIMIT {
            return Err(GmmuError::AddressOutOfRange);
        }
        let page_count = size / ps_bytes;
        let last_pa_off = (page_count - 1)
            .checked_mul(ps_bytes)
            .ok_or(GmmuError::AddressOutOfRange)?;
        let last_pa = pa_start
            .checked_add(last_pa_off)
            .ok_or(GmmuError::AddressOutOfRange)?;
        // Validate PTE encoding on first and last page before touching arena.
        let _ = encode_pte_v2(
            PteV2 {
                valid: true,
                aperture: attr.aperture,
                cache_volatile: attr.cache_volatile,
                encrypted: attr.encrypted,
                privileged: attr.privileged,
                read_only: attr.read_only,
                atomic_disable: attr.atomic_disable,
                address: pa_start,
                comptagline: attr.comptagline,
                kind: attr.kind,
            },
            attr.page_size,
        )?;
        let _ = encode_pte_v2(
            PteV2 {
                valid: true,
                aperture: attr.aperture,
                cache_volatile: attr.cache_volatile,
                encrypted: attr.encrypted,
                privileged: attr.privileged,
                read_only: attr.read_only,
                atomic_disable: attr.atomic_disable,
                address: last_pa,
                comptagline: attr.comptagline,
                kind: attr.kind,
            },
            attr.page_size,
        )?;

        // Check overlap, write count, and required table allocations accurately.
        let mut needed_4k_pages = 0usize;
        let mut needed_64k_slots = 0usize;
        let mut needed_writes = 0usize;
        let mut prev_pde3: Option<usize> = None;
        let mut prev_pde2: Option<(usize, usize)> = None;
        let mut prev_pde1: Option<(usize, usize, usize)> = None;
        let mut prev_pde0: Option<(usize, usize, usize, usize)> = None;

        let mut cur_va = va_start;
        while cur_va < va_end {
            let idx = va_indices_ga10x(cur_va)?;
            let pde3_raw = self.read_word(idx.pde3)?;
            let pde3 = decode_single_pde_v2(pde3_raw)?;
            let mut pde2_base = None;
            if pde3.aperture == PdeAperture::Invalid {
                if prev_pde3 != Some(idx.pde3) {
                    needed_4k_pages += 1;
                    needed_writes += 1;
                    prev_pde3 = Some(idx.pde3);
                    prev_pde2 = None;
                    prev_pde1 = None;
                    prev_pde0 = None;
                }
            } else {
                pde2_base = Some(self.pa_to_word_base(pde3.address)?);
            }

            let mut pde1_base = None;
            if let Some(b2) = pde2_base {
                let pde2 = decode_single_pde_v2(self.read_word(b2 + idx.pde2)?)?;
                if pde2.aperture == PdeAperture::Invalid {
                    if prev_pde2 != Some((idx.pde3, idx.pde2)) {
                        needed_4k_pages += 1;
                        needed_writes += 1;
                        prev_pde2 = Some((idx.pde3, idx.pde2));
                        prev_pde1 = None;
                        prev_pde0 = None;
                    }
                } else {
                    pde1_base = Some(self.pa_to_word_base(pde2.address)?);
                }
            } else if prev_pde2 != Some((idx.pde3, idx.pde2)) {
                needed_4k_pages += 1;
                needed_writes += 1;
                prev_pde2 = Some((idx.pde3, idx.pde2));
                prev_pde1 = None;
                prev_pde0 = None;
            }

            let mut pde0_base = None;
            if let Some(b1) = pde1_base {
                let pde1 = decode_single_pde_v2(self.read_word(b1 + idx.pde1)?)?;
                if pde1.aperture == PdeAperture::Invalid {
                    if prev_pde1 != Some((idx.pde3, idx.pde2, idx.pde1)) {
                        needed_4k_pages += 1;
                        needed_writes += 1;
                        prev_pde1 = Some((idx.pde3, idx.pde2, idx.pde1));
                        prev_pde0 = None;
                    }
                } else {
                    pde0_base = Some(self.pa_to_word_base(pde1.address)?);
                }
            } else if prev_pde1 != Some((idx.pde3, idx.pde2, idx.pde1)) {
                needed_4k_pages += 1;
                needed_writes += 1;
                prev_pde1 = Some((idx.pde3, idx.pde2, idx.pde1));
                prev_pde0 = None;
            }

            if let Some(b0) = pde0_base {
                let lo = self.read_word(b0 + idx.pde0 * 2)?;
                let hi = self.read_word(b0 + idx.pde0 * 2 + 1)?;
                let pde0 = decode_pde0_v2([lo, hi])?;
                match (attr.page_size, pde0) {
                    (_, Pde0Entry::Huge2MPte(_)) => return Err(GmmuError::Overlap),
                    (PageSize::M2, Pde0Entry::Dual(d)) => {
                        if d.big.aperture != PdeAperture::Invalid
                            || d.small.aperture != PdeAperture::Invalid
                        {
                            return Err(GmmuError::Overlap);
                        }
                        needed_writes += 2; // 16-byte dual PDE0 slot
                    }
                    (PageSize::K64, Pde0Entry::Dual(d)) => {
                        if d.big.aperture == PdeAperture::Invalid {
                            if prev_pde0 != Some((idx.pde3, idx.pde2, idx.pde1, idx.pde0)) {
                                needed_64k_slots += 1;
                                needed_writes += 2;
                                prev_pde0 = Some((idx.pde3, idx.pde2, idx.pde1, idx.pde0));
                            }
                        } else {
                            let pt64 = self.pa_to_word_base(d.big.address)?;
                            if (self.read_word(pt64 + idx.pte_64k)? & 1) != 0 {
                                return Err(GmmuError::Overlap);
                            }
                        }
                        if d.small.aperture != PdeAperture::Invalid {
                            let pt4 = self.pa_to_word_base(d.small.address)?;
                            let start_4k = idx.pte_64k * 16;
                            let mut sub = 0usize;
                            while sub < 16 {
                                if (self.read_word(pt4 + start_4k + sub)? & 1) != 0 {
                                    return Err(GmmuError::Overlap);
                                }
                                sub += 1;
                            }
                        }
                        needed_writes += 1;
                    }
                    (PageSize::K4, Pde0Entry::Dual(d)) => {
                        if d.big.aperture != PdeAperture::Invalid {
                            let pt64 = self.pa_to_word_base(d.big.address)?;
                            if (self.read_word(pt64 + idx.pte_64k)? & 1) != 0 {
                                return Err(GmmuError::Overlap);
                            }
                        }
                        if d.small.aperture == PdeAperture::Invalid {
                            if prev_pde0 != Some((idx.pde3, idx.pde2, idx.pde1, idx.pde0)) {
                                needed_4k_pages += 1;
                                needed_writes += 2;
                                prev_pde0 = Some((idx.pde3, idx.pde2, idx.pde1, idx.pde0));
                            }
                        } else {
                            let pt4 = self.pa_to_word_base(d.small.address)?;
                            if (self.read_word(pt4 + idx.pte_4k)? & 1) != 0 {
                                return Err(GmmuError::Overlap);
                            }
                        }
                        needed_writes += 1;
                    }
                }
            } else {
                match attr.page_size {
                    PageSize::M2 => {
                        needed_writes += 2;
                    }
                    PageSize::K64 => {
                        if prev_pde0 != Some((idx.pde3, idx.pde2, idx.pde1, idx.pde0)) {
                            needed_64k_slots += 1;
                            needed_writes += 2;
                            prev_pde0 = Some((idx.pde3, idx.pde2, idx.pde1, idx.pde0));
                        }
                        needed_writes += 1;
                    }
                    PageSize::K4 => {
                        if prev_pde0 != Some((idx.pde3, idx.pde2, idx.pde1, idx.pde0)) {
                            needed_4k_pages += 1;
                            needed_writes += 2;
                            prev_pde0 = Some((idx.pde3, idx.pde2, idx.pde1, idx.pde0));
                        }
                        needed_writes += 1;
                    }
                }
            }

            cur_va += ps_bytes;
        }

        // Check 64K slab capacity + 4K page capacity.
        let free_in_cur_slab = if self.slab_64k_word_base.is_some() {
            (16u32 - self.slab_64k_used_mask.count_ones()) as usize
        } else {
            0
        };
        let extra_slab_pages = if needed_64k_slots > free_in_cur_slab {
            (needed_64k_slots - free_in_cur_slab).div_ceil(16)
        } else {
            0
        };
        let total_needed_pages = needed_4k_pages + extra_slab_pages;
        if self.next_page_4k + total_needed_pages > self.total_pages_4k {
            return Err(GmmuError::ArenaExhausted);
        }
        if needed_writes > out_cap {
            return Err(GmmuError::WriteBufferTooSmall);
        }
        Ok(())
    }

    fn ensure_single_pde(
        &mut self,
        table_word_base: usize,
        entry_idx: usize,
        out: &mut [EntryWrite],
        written: &mut usize,
    ) -> Result<usize, GmmuError> {
        let word_idx = table_word_base + entry_idx;
        let raw = self.read_word(word_idx)?;
        let pde = decode_single_pde_v2(raw)?;
        if pde.aperture != PdeAperture::Invalid {
            return self.pa_to_word_base(pde.address);
        }
        let (child_base, child_pa) = self.alloc_4k_page()?;
        // Host-resident tables carry VOL (`gp100_vmm_pde`, vmmgp100.c:240-243);
        // directory PDEs never set bit 5 (`priv_bit: false`).
        let new_raw = encode_single_pde_v2(SinglePdeV2 {
            aperture: self.table_aperture,
            volatile_bit: self.table_aperture == PdeAperture::SystemCoherent,
            priv_bit: false,
            address: child_pa,
        })?;
        self.write_word_recorded(word_idx, new_raw, out, written)?;
        Ok(child_base)
    }

    /// Maps `[va_start, va_start + size)` -> `[pa_start, pa_start + size)` using
    /// `attr.page_size`, writing into the arena and recording every ordered 8-byte
    /// entry write `(offset, value)` in `out_writes`. Atomic on error.
    pub fn map_range(
        &mut self,
        va_start: u64,
        pa_start: u64,
        size: u64,
        attr: MapAttr,
        out_writes: &mut [EntryWrite],
    ) -> Result<usize, GmmuError> {
        self.dry_run_map_check(va_start, pa_start, size, attr, out_writes.len())?;

        let ps_bytes = attr.page_size.bytes();
        let va_end = va_start + size;
        let mut cur_va = va_start;
        let mut cur_pa = pa_start;
        let mut written = 0usize;

        while cur_va < va_end {
            let idx = va_indices_ga10x(cur_va)?;
            let b2 = self.ensure_single_pde(0, idx.pde3, out_writes, &mut written)?;
            let b1 = self.ensure_single_pde(b2, idx.pde2, out_writes, &mut written)?;
            let b0 = self.ensure_single_pde(b1, idx.pde1, out_writes, &mut written)?;

            let pde0_word = b0 + idx.pde0 * 2;
            let pte_val = encode_pte_v2(
                PteV2 {
                    valid: true,
                    aperture: attr.aperture,
                    cache_volatile: attr.cache_volatile,
                    encrypted: attr.encrypted,
                    privileged: attr.privileged,
                    read_only: attr.read_only,
                    atomic_disable: attr.atomic_disable,
                    address: cur_pa,
                    comptagline: attr.comptagline,
                    kind: attr.kind,
                },
                attr.page_size,
            )?;

            match attr.page_size {
                PageSize::M2 => {
                    self.write_word_recorded(pde0_word, pte_val, out_writes, &mut written)?;
                    self.write_word_recorded(pde0_word + 1, 0, out_writes, &mut written)?;
                }
                PageSize::K64 => {
                    let lo = self.read_word(pde0_word)?;
                    let hi = self.read_word(pde0_word + 1)?;
                    let mut dual = match decode_pde0_v2([lo, hi])? {
                        Pde0Entry::Dual(d) => d,
                        Pde0Entry::Huge2MPte(_) => return Err(GmmuError::Overlap),
                    };
                    let pt64_base = if dual.big.aperture == PdeAperture::Invalid {
                        let (base, pa) = self.alloc_64k_table()?;
                        dual.big = DualPdeHalf {
                            aperture: self.table_aperture,
                            volatile_bit: self.table_aperture == PdeAperture::SystemCoherent,
                            address: pa,
                        };
                        let [new_lo, new_hi] = encode_dual_pde_v2(dual)?;
                        self.write_word_recorded(pde0_word, new_lo, out_writes, &mut written)?;
                        self.write_word_recorded(pde0_word + 1, new_hi, out_writes, &mut written)?;
                        base
                    } else {
                        self.pa_to_word_base(dual.big.address)?
                    };
                    self.write_word_recorded(
                        pt64_base + idx.pte_64k,
                        pte_val,
                        out_writes,
                        &mut written,
                    )?;
                }
                PageSize::K4 => {
                    let lo = self.read_word(pde0_word)?;
                    let hi = self.read_word(pde0_word + 1)?;
                    let mut dual = match decode_pde0_v2([lo, hi])? {
                        Pde0Entry::Dual(d) => d,
                        Pde0Entry::Huge2MPte(_) => return Err(GmmuError::Overlap),
                    };
                    let pt4_base = if dual.small.aperture == PdeAperture::Invalid {
                        let (base, pa) = self.alloc_4k_page()?;
                        dual.small = DualPdeHalf {
                            aperture: self.table_aperture,
                            volatile_bit: self.table_aperture == PdeAperture::SystemCoherent,
                            address: pa,
                        };
                        let [new_lo, new_hi] = encode_dual_pde_v2(dual)?;
                        self.write_word_recorded(pde0_word, new_lo, out_writes, &mut written)?;
                        self.write_word_recorded(pde0_word + 1, new_hi, out_writes, &mut written)?;
                        base
                    } else {
                        self.pa_to_word_base(dual.small.address)?
                    };
                    self.write_word_recorded(
                        pt4_base + idx.pte_4k,
                        pte_val,
                        out_writes,
                        &mut written,
                    )?;
                }
            }

            cur_va += ps_bytes;
            cur_pa += ps_bytes;
        }

        Ok(written)
    }

    /// Unmaps `[va_start, va_start + size)` at `page_size` granularity, clearing leaf
    /// entries and recording ordered 8-byte writes into `out_writes`. Atomic on buffer error.
    pub fn unmap_range(
        &mut self,
        va_start: u64,
        size: u64,
        page_size: PageSize,
        out_writes: &mut [EntryWrite],
    ) -> Result<usize, GmmuError> {
        if size == 0 {
            return Err(GmmuError::InvalidArgument);
        }
        let ps_bytes = page_size.bytes();
        let mask = page_size.align_mask();
        if (va_start & mask) != 0 || (size & mask) != 0 {
            return Err(GmmuError::Alignment);
        }
        let va_end = va_start
            .checked_add(size)
            .ok_or(GmmuError::AddressOutOfRange)?;
        if va_end > GA10X_VA_LIMIT {
            return Err(GmmuError::AddressOutOfRange);
        }

        // Pass 1: count writes needed so `WriteBufferTooSmall` never leaves partial edits.
        let mut needed_writes = 0usize;
        let mut cur_va = va_start;
        while cur_va < va_end {
            if let Some(leaf) = self.lookup(cur_va)? {
                if leaf.page_size != page_size {
                    return Err(GmmuError::InvalidArgument);
                }
                needed_writes += if page_size == PageSize::M2 { 2 } else { 1 };
            }
            cur_va += ps_bytes;
        }
        if needed_writes > out_writes.len() {
            return Err(GmmuError::WriteBufferTooSmall);
        }

        // Pass 2: clear mapped entries and record writes.
        let mut written = 0usize;
        cur_va = va_start;
        while cur_va < va_end {
            let idx = va_indices_ga10x(cur_va)?;
            let pde3 = decode_single_pde_v2(self.read_word(idx.pde3)?)?;
            if pde3.aperture != PdeAperture::Invalid {
                let b2 = self.pa_to_word_base(pde3.address)?;
                let pde2 = decode_single_pde_v2(self.read_word(b2 + idx.pde2)?)?;
                if pde2.aperture != PdeAperture::Invalid {
                    let b1 = self.pa_to_word_base(pde2.address)?;
                    let pde1 = decode_single_pde_v2(self.read_word(b1 + idx.pde1)?)?;
                    if pde1.aperture != PdeAperture::Invalid {
                        let b0 = self.pa_to_word_base(pde1.address)?;
                        let pde0_word = b0 + idx.pde0 * 2;
                        let lo = self.read_word(pde0_word)?;
                        let hi = self.read_word(pde0_word + 1)?;
                        match decode_pde0_v2([lo, hi])? {
                            Pde0Entry::Huge2MPte(p) if p.valid && page_size == PageSize::M2 => {
                                self.write_word_recorded(pde0_word, 0, out_writes, &mut written)?;
                                self.write_word_recorded(
                                    pde0_word + 1,
                                    0,
                                    out_writes,
                                    &mut written,
                                )?;
                            }
                            Pde0Entry::Dual(d) => match page_size {
                                PageSize::K64 if d.big.aperture != PdeAperture::Invalid => {
                                    let pt64 = self.pa_to_word_base(d.big.address)?;
                                    if (self.read_word(pt64 + idx.pte_64k)? & 1) != 0 {
                                        self.write_word_recorded(
                                            pt64 + idx.pte_64k,
                                            0,
                                            out_writes,
                                            &mut written,
                                        )?;
                                    }
                                }
                                PageSize::K4 if d.small.aperture != PdeAperture::Invalid => {
                                    let pt4 = self.pa_to_word_base(d.small.address)?;
                                    if (self.read_word(pt4 + idx.pte_4k)? & 1) != 0 {
                                        self.write_word_recorded(
                                            pt4 + idx.pte_4k,
                                            0,
                                            out_writes,
                                            &mut written,
                                        )?;
                                    }
                                }
                                _ => {}
                            },
                            _ => {}
                        }
                    }
                }
            }
            cur_va += ps_bytes;
        }

        Ok(written)
    }

    /// Walks the 5-level `PDE3 -> PDE2 -> PDE1 -> PDE0 -> PTE` hierarchy for `va`.
    pub fn walk(&self, va: u64) -> Result<PageWalk, GmmuError> {
        let idx = va_indices_ga10x(va)?;
        let pde3_raw = self.read_word(idx.pde3)?;
        let pde3 = decode_single_pde_v2(pde3_raw)?;
        if pde3.aperture == PdeAperture::Invalid {
            return Ok(PageWalk {
                va,
                indices: idx,
                pde3_raw,
                pde2_raw: None,
                pde1_raw: None,
                pde0_raw: None,
                leaf: WalkLeaf::Unmapped {
                    stopped_at: MmuLevel::Pde3,
                },
            });
        }

        let b2 = self.pa_to_word_base(pde3.address)?;
        let pde2_raw = self.read_word(b2 + idx.pde2)?;
        let pde2 = decode_single_pde_v2(pde2_raw)?;
        if pde2.aperture == PdeAperture::Invalid {
            return Ok(PageWalk {
                va,
                indices: idx,
                pde3_raw,
                pde2_raw: Some(pde2_raw),
                pde1_raw: None,
                pde0_raw: None,
                leaf: WalkLeaf::Unmapped {
                    stopped_at: MmuLevel::Pde2,
                },
            });
        }

        let b1 = self.pa_to_word_base(pde2.address)?;
        let pde1_raw = self.read_word(b1 + idx.pde1)?;
        let pde1 = decode_single_pde_v2(pde1_raw)?;
        if pde1.aperture == PdeAperture::Invalid {
            return Ok(PageWalk {
                va,
                indices: idx,
                pde3_raw,
                pde2_raw: Some(pde2_raw),
                pde1_raw: Some(pde1_raw),
                pde0_raw: None,
                leaf: WalkLeaf::Unmapped {
                    stopped_at: MmuLevel::Pde1,
                },
            });
        }

        let b0 = self.pa_to_word_base(pde1.address)?;
        let pde0_lo = self.read_word(b0 + idx.pde0 * 2)?;
        let pde0_hi = self.read_word(b0 + idx.pde0 * 2 + 1)?;
        let pde0_pair = [pde0_lo, pde0_hi];
        match decode_pde0_v2(pde0_pair)? {
            Pde0Entry::Huge2MPte(pte) => {
                let leaf = if pte.valid {
                    WalkLeaf::Mapped(MappedPage {
                        page_size: PageSize::M2,
                        pte_raw: pde0_lo,
                        pte,
                    })
                } else {
                    WalkLeaf::Unmapped {
                        stopped_at: MmuLevel::Pde0,
                    }
                };
                Ok(PageWalk {
                    va,
                    indices: idx,
                    pde3_raw,
                    pde2_raw: Some(pde2_raw),
                    pde1_raw: Some(pde1_raw),
                    pde0_raw: Some(pde0_pair),
                    leaf,
                })
            }
            Pde0Entry::Dual(dual) => {
                if dual.big.aperture != PdeAperture::Invalid {
                    let pt64 = self.pa_to_word_base(dual.big.address)?;
                    let pte_raw = self.read_word(pt64 + idx.pte_64k)?;
                    let pte = decode_pte_v2(pte_raw);
                    if pte.valid {
                        return Ok(PageWalk {
                            va,
                            indices: idx,
                            pde3_raw,
                            pde2_raw: Some(pde2_raw),
                            pde1_raw: Some(pde1_raw),
                            pde0_raw: Some(pde0_pair),
                            leaf: WalkLeaf::Mapped(MappedPage {
                                page_size: PageSize::K64,
                                pte_raw,
                                pte,
                            }),
                        });
                    }
                }
                if dual.small.aperture != PdeAperture::Invalid {
                    let pt4 = self.pa_to_word_base(dual.small.address)?;
                    let pte_raw = self.read_word(pt4 + idx.pte_4k)?;
                    let pte = decode_pte_v2(pte_raw);
                    if pte.valid {
                        return Ok(PageWalk {
                            va,
                            indices: idx,
                            pde3_raw,
                            pde2_raw: Some(pde2_raw),
                            pde1_raw: Some(pde1_raw),
                            pde0_raw: Some(pde0_pair),
                            leaf: WalkLeaf::Mapped(MappedPage {
                                page_size: PageSize::K4,
                                pte_raw,
                                pte,
                            }),
                        });
                    }
                }
                let stopped_at = if dual.small.aperture != PdeAperture::Invalid {
                    MmuLevel::Pte4k
                } else if dual.big.aperture != PdeAperture::Invalid {
                    MmuLevel::Pte64k
                } else {
                    MmuLevel::Pde0
                };
                Ok(PageWalk {
                    va,
                    indices: idx,
                    pde3_raw,
                    pde2_raw: Some(pde2_raw),
                    pde1_raw: Some(pde1_raw),
                    pde0_raw: Some(pde0_pair),
                    leaf: WalkLeaf::Unmapped { stopped_at },
                })
            }
        }
    }

    /// Looks up the leaf mapping for `va`, returning `None` if unmapped.
    pub fn lookup(&self, va: u64) -> Result<Option<MappedPage>, GmmuError> {
        match self.walk(va)?.leaf {
            WalkLeaf::Mapped(page) => Ok(Some(page)),
            WalkLeaf::Unmapped { .. } => Ok(None),
        }
    }
}

// ---------------------------------------------------------------------------
// TLB-invalidate request descriptors (no MMIO inside)
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TlbInvalidateScope {
    AllVa,
    TargetedVa {
        va_start: u64,
        size: u64,
        page_size: PageSize,
    },
}

/// Page table cache invalidation level (`NVC46F_MEM_OP_C_TLB_INVALIDATE_PAGE_TABLE_LEVEL_*`, `clc46f.h:160-168`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TlbInvalidateLevel {
    All,
    PteOnly,
    UpToPde0,
    UpToPde1,
    UpToPde2,
    UpToPde3,
}

impl TlbInvalidateLevel {
    pub const fn encode_c46f(self) -> u32 {
        match self {
            Self::All => 0,
            Self::PteOnly => 1,
            Self::UpToPde0 => 2,
            Self::UpToPde1 => 3,
            Self::UpToPde2 => 4,
            Self::UpToPde3 => 5,
        }
    }
}

/// Pure TLB invalidation request descriptor (produces register/method plans without MMIO).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TlbInvalidateRequest {
    pub pdb_pa: u64,
    pub pdb_aperture: PdeAperture,
    pub all_pdbs: bool,
    pub scope: TlbInvalidateScope,
    pub level: TlbInvalidateLevel,
    pub gpc_enable: bool,
    pub sysmembar: bool,
    pub ack_globally: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegWrite32 {
    pub offset: u32,
    pub value: u32,
}

/// Ordered BAR0 PRI / VF VREG TLB invalidation descriptor sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TlbRegPlan {
    pub writes: [RegWrite32; 3],
    pub len: usize,
}

/// Ordered `NVC46F_MEM_OP_A..D` host channel method sequence (`clc46f.h:119-181`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TlbHostMethodPlan {
    pub methods: [RegWrite32; 4],
    pub log2_invalidation_size_4k: u32,
}

impl TlbInvalidateRequest {
    fn validate(&self) -> Result<u32, GmmuError> {
        if !self.all_pdbs {
            if self.pdb_aperture == PdeAperture::Invalid {
                return Err(GmmuError::InvalidArgument);
            }
            if (self.pdb_pa & (PAGE_SIZE_4K - 1)) != 0 {
                return Err(GmmuError::Alignment);
            }
        }
        match self.scope {
            TlbInvalidateScope::AllVa => Ok(0),
            TlbInvalidateScope::TargetedVa {
                va_start,
                size,
                page_size,
            } => {
                if size == 0 {
                    return Err(GmmuError::InvalidArgument);
                }
                let mask = page_size.align_mask();
                if (va_start & mask) != 0 || (size & mask) != 0 {
                    return Err(GmmuError::Alignment);
                }
                let end_excl = va_start
                    .checked_add(size)
                    .ok_or(GmmuError::AddressOutOfRange)?;
                if end_excl > GA10X_VA_LIMIT {
                    return Err(GmmuError::AddressOutOfRange);
                }
                // `uvm_turing_host.c:330-347`: log2_invalidation_size = fls(end ^ base) + 1 - 12
                let end_incl = end_excl - 1;
                let diff = end_incl ^ va_start;
                let log2_bytes = if diff == 0 {
                    page_size.shift()
                } else {
                    (64 - diff.leading_zeros()).max(12)
                };
                Ok(log2_bytes - 12)
            }
        }
    }

    /// Generates `NVC46F_MEM_OP_A..D` method writes (`clc46f.h:119-181`, `uvm_turing_host.c:241-401`).
    pub fn to_host_methods(&self) -> Result<TlbHostMethodPlan, GmmuError> {
        let log2_4k = self.validate()?;
        if log2_4k > 0x3f {
            return Err(GmmuError::AddressOutOfRange);
        }

        let sysmembar_bit = if self.sysmembar { 1u32 << 11 } else { 0 };
        let (op_a, op_b, op_d_op) = match self.scope {
            TlbInvalidateScope::AllVa => {
                (sysmembar_bit, 0u32, NVC46F_MEM_OP_D_OP_MMU_TLB_INVALIDATE)
            }
            TlbInvalidateScope::TargetedVa { va_start, .. } => {
                let va_pfn = va_start >> 12;
                let va_lo = ((va_pfn & 0xf_ffff) as u32) << 12; // 31:12
                let va_hi = (va_pfn >> 20) as u32; // 31:0
                (
                    (log2_4k & 0x3f) | sysmembar_bit | va_lo,
                    va_hi,
                    NVC46F_MEM_OP_D_OP_MMU_TLB_INVALIDATE_TARGETED,
                )
            }
        };

        let pdb_all_bit = if self.all_pdbs { 1u32 << 0 } else { 0 };
        let gpc_disable_bit = if self.gpc_enable { 0 } else { 1u32 << 1 };
        let ack_bits = if self.ack_globally { 1u32 << 5 } else { 0 };
        let level_bits = (self.level.encode_c46f() & 0x7) << 7;
        let ap_bits = match self.pdb_aperture {
            PdeAperture::Video | PdeAperture::Invalid => 0u32,
            PdeAperture::SystemCoherent => 2u32 << 10,
            PdeAperture::SystemNonCoherent => 3u32 << 10,
        };
        let pdb_pfn = if self.all_pdbs { 0 } else { self.pdb_pa >> 12 };
        let pdb_lo = ((pdb_pfn & 0xf_ffff) as u32) << 12; // 31:12
        let pdb_hi = (pdb_pfn >> 20) as u32 & 0x07ff_ffff; // 26:0

        let op_c = pdb_all_bit | gpc_disable_bit | ack_bits | level_bits | ap_bits | pdb_lo;
        let op_d = ((op_d_op & 0x1f) << 27) | pdb_hi;

        Ok(TlbHostMethodPlan {
            methods: [
                RegWrite32 {
                    offset: NVC46F_MEM_OP_A,
                    value: op_a,
                },
                RegWrite32 {
                    offset: NVC46F_MEM_OP_B,
                    value: op_b,
                },
                RegWrite32 {
                    offset: NVC46F_MEM_OP_C,
                    value: op_c,
                },
                RegWrite32 {
                    offset: NVC46F_MEM_OP_D,
                    value: op_d,
                },
            ],
            log2_invalidation_size_4k: log2_4k,
        })
    }

    /// Generates legacy PRI BAR0 register writes (`gm107/dev_fb.h:29-47`, `vmmgp100.c:568-569`).
    pub fn to_pri_writes(&self) -> Result<TlbRegPlan, GmmuError> {
        let _ = self.validate()?;
        let trigger_base = (1u32 << 31) | 1u32; // TRIGGER(31) | ALL_VA(0)
        if self.all_pdbs {
            return Ok(TlbRegPlan {
                writes: [
                    RegWrite32 {
                        offset: NV_PFB_PRI_MMU_INVALIDATE,
                        value: trigger_base | (1u32 << 1), // ALL_PDB(1)
                    },
                    RegWrite32 {
                        offset: 0,
                        value: 0,
                    },
                    RegWrite32 {
                        offset: 0,
                        value: 0,
                    },
                ],
                len: 1,
            });
        }
        let ap_bit = match self.pdb_aperture {
            PdeAperture::Video => 0u32,
            _ => 1u32 << 1, // SYS_MEM
        };
        let pdb_lo = (((self.pdb_pa >> 12) as u32) << 4) | ap_bit;
        let pdb_hi = (self.pdb_pa >> 40) as u32;
        Ok(TlbRegPlan {
            writes: [
                RegWrite32 {
                    offset: NV_PFB_PRI_MMU_INVALIDATE_PDB,
                    value: pdb_lo,
                },
                RegWrite32 {
                    offset: NV_PFB_PRI_MMU_INVALIDATE_PDB_HI,
                    value: pdb_hi,
                },
                RegWrite32 {
                    offset: NV_PFB_PRI_MMU_INVALIDATE,
                    value: trigger_base,
                },
            ],
            len: 3,
        })
    }

    /// Generates Turing/Ampere BAR0 VF VREG writes (`0xb830a0`/`0xb830a4`/`0xb830b0`, `vmmtu102.c:39-43`).
    pub fn to_vf_vreg_writes(&self) -> Result<TlbRegPlan, GmmuError> {
        let _ = self.validate()?;
        let pdb_shifted = if self.all_pdbs { 0 } else { self.pdb_pa >> 8 };
        let pdb_lo = pdb_shifted as u32;
        let pdb_hi = (pdb_shifted >> 32) as u32;
        let mut trig = (1u32 << 31) | 1u32; // TRIGGER | PAGE_ALL
        if self.all_pdbs {
            trig |= 1u32 << 1; // ALL_PDB
        }
        if !self.gpc_enable {
            trig |= 1u32 << 2; // HUB_ONLY
        }
        if self.sysmembar {
            trig |= 1u32 << 6;
        }
        if self.ack_globally {
            trig |= 1u32 << 7;
        }
        Ok(TlbRegPlan {
            writes: [
                RegWrite32 {
                    offset: NV_VF_MMU_INVALIDATE_PDB_LO,
                    value: pdb_lo,
                },
                RegWrite32 {
                    offset: NV_VF_MMU_INVALIDATE_PDB_HI,
                    value: pdb_hi,
                },
                RegWrite32 {
                    offset: NV_VF_MMU_INVALIDATE_TRIGGER,
                    value: trig,
                },
            ],
            len: 3,
        })
    }
}

#[cfg(test)]
mod tests;
