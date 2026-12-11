//! Turing (`TU10x`/`TU11x`) GSP-RM engine-table filtering rules.
//!
//! Ported from `nvdriver/src/nvidia/src/gpu/gsp_split_turing.rs` (`#![no_std]`, `#![forbid(unsafe_code)]`).

/// `NV2080_ENGINE_TYPE_SEC2`.
const ENGINE_SEC2: u32 = 0x26;
/// `NV2080_ENGINE_TYPE_COPY0` and copy engine count (`NV2080_ENGINE_TYPE_COPY_SIZE`).
const ENGINE_COPY0: u32 = 9;
const ENGINE_COPIES: u32 = 10;

/// Returns whether the kernel side exposes engine `t` (`NV2080_ENGINE_TYPE`) on a `TU1xx` GPU:
/// present in `GspStaticConfigInfo.engineCaps`, not `SEC2`, and not stubbed in `stubbedCeMask`.
pub const fn engine_exposed(caps: &[u32; 3], stubbed_ce_mask: u32, t: u32) -> bool {
    if t >= 96 || t == ENGINE_SEC2 {
        return false;
    }
    if t >= ENGINE_COPY0
        && t < ENGINE_COPY0 + ENGINE_COPIES
        && (stubbed_ce_mask >> (t - ENGINE_COPY0)) & 1 != 0
    {
        return false;
    }
    let word = match t / 32 {
        0 => caps[0],
        1 => caps[1],
        _ => caps[2],
    };
    (word >> (t % 32)) & 1 != 0
}

/// Adds copy engines from `caps` that have no valid runlist bit to `stubbed_ce_mask`.
pub const fn stubbed_without_runlist(
    stubbed_ce_mask: u32,
    caps: &[u32; 3],
    runlist_valid: u64,
) -> u32 {
    let mut mask = stubbed_ce_mask;
    let mut i = 0;
    while i < ENGINE_COPIES {
        let t = ENGINE_COPY0 + i;
        if (caps[0] >> t) & 1 != 0 && (runlist_valid >> t) & 1 == 0 {
            mask |= 1 << i;
        }
        i += 1;
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turing_engine_exposure_filters_sec2_and_stubbed_ce() {
        let caps = [0x0808_3e02u32, 0, 0];
        assert!(engine_exposed(&caps, 0, 1)); // GR0
        assert!(engine_exposed(&caps, 0, 9)); // COPY0
        assert!(!engine_exposed(&[0, 1 << 6, 0], 0, ENGINE_SEC2));
        let m = stubbed_without_runlist(0, &caps, (1 << 1) | (1 << 11) | (1 << 12));
        assert_eq!(m, 0b1_0011);
        assert!(!engine_exposed(&caps, m, 9));
        assert!(engine_exposed(&caps, m, 11));
        // [V] Engine 95 reads the third caps word; engine 96 does not exist.
        assert!(engine_exposed(&[0, 0, 1 << 31], 0, 95));
        assert!(!engine_exposed(&[0, 0, 1 << 31], 0, 96));
    }
}
