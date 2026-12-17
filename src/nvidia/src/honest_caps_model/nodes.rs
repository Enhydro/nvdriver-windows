//! Canonical engine-node table and proof-gated node enumeration for the
//! Tier-0 minimal-honest caps model.
//!
//! `[D]` WDK `DXGK_GPUENGINETOPOLOGY` / `DXGK_NODEMETADATA`; `[A]`
//! `src/nvidia/src/gpu/submit_model.rs` `AMPERE_WDDM_NODES`,
//! `src/nvidia/src/rmapi/mod.rs` `fill_node_metadata`,
//! `docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md` §2/§9, and
//! `docs/CAPS_HANDSHAKE_AUDIT.md` (mask extra engine nodes until proven).

use super::constants::TIER0_BASE_CORE_NODE_COUNT;
use super::types::{CapsProofs, NodeEnumeration, Tier0NodeKind, Tier0NodeRow};

/// Canonical 8-row node table mirroring `AMPERE_WDDM_NODES` /
/// `fill_node_metadata` ordinals 0..7. `[A]`
/// `src/nvidia/src/gpu/submit_model.rs` (`AMPERE_WDDM_NODES`),
/// `src/nvidia/src/rmapi/mod.rs` (`fill_node_metadata`), and
/// `docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md` §2 ("current Ampere node table is
/// eight rows"). The WDDM 2.6 baseline only exposed count 6 while the handler
/// answered ordinals 6/7; Tier-0 derives the count from the admitted prefix of
/// this one table.
pub const TIER0_NODE_TABLE: [Tier0NodeRow; 8] = [
    Tier0NodeRow {
        ordinal: 0,
        kind: Tier0NodeKind::ThreeD,
        base_core: true,
    },
    Tier0NodeRow {
        ordinal: 1,
        kind: Tier0NodeKind::Copy,
        base_core: true,
    },
    Tier0NodeRow {
        ordinal: 2,
        kind: Tier0NodeKind::Paging,
        base_core: true,
    },
    Tier0NodeRow {
        ordinal: 3,
        kind: Tier0NodeKind::Compute,
        base_core: true,
    },
    Tier0NodeRow {
        ordinal: 4,
        kind: Tier0NodeKind::VideoDecode,
        base_core: false,
    },
    Tier0NodeRow {
        ordinal: 5,
        kind: Tier0NodeKind::VideoEncode,
        base_core: false,
    },
    Tier0NodeRow {
        ordinal: 6,
        kind: Tier0NodeKind::ExtraCopy,
        base_core: false,
    },
    Tier0NodeRow {
        ordinal: 7,
        kind: Tier0NodeKind::OpticalFlow,
        base_core: false,
    },
];

/// Proof bit for an extra node ordinal (4..=7); returns 0 for base-core or
/// out-of-range ordinals. `[A]` `docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md` §2/§9.
pub const fn extra_node_proof_bit(ordinal: u32) -> u8 {
    if ordinal >= TIER0_BASE_CORE_NODE_COUNT && ordinal < TIER0_NODE_TABLE.len() as u32 {
        1u8 << ordinal
    } else {
        0
    }
}

/// Derives the admitted contiguous node prefix from proofs (base 4 retained;
/// extra ordinals 4..7 admitted only in order when their proof bit is set).
/// `[D]` WDK `DXGK_GPUENGINETOPOLOGY`/`DXGK_NODEMETADATA`; `[A]`
/// `docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md` §2/§9 S1/S2 and
/// `docs/CAPS_HANDSHAKE_AUDIT.md` (mask extra nodes until proven).
pub const fn enumerate_nodes(proofs: &CapsProofs) -> NodeEnumeration {
    let mut count = TIER0_BASE_CORE_NODE_COUNT;
    while count < TIER0_NODE_TABLE.len() as u32 {
        if (proofs.extra_node_proofs & (1u8 << count)) == 0 {
            break;
        }
        count += 1;
    }
    NodeEnumeration {
        nb_asymmetric_processing_nodes: count,
        admitted_mask: (1u16 << count) - 1,
    }
}

/// Convenience predicate: true when `DxgkDdiGetNodeMetadata` may answer `ordinal`.
pub const fn node_metadata_admitted(proofs: &CapsProofs, ordinal: u32) -> bool {
    ordinal < enumerate_nodes(proofs).nb_asymmetric_processing_nodes
}
