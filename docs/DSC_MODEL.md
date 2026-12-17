# DSC feasibility planner model (pure logic, no PPS programming)

**[A]** Static analysis from public VESA specs and repo codecs; **[V]** offline tests in [`src/nvidia/src/gpu/display/dsc_model.rs`](../src/nvidia/src/gpu/display/dsc_model.rs) and [`dsc_model/tests.rs`](../src/nvidia/src/gpu/display/dsc_model/tests.rs). No VM or hardware execution. The model computes a feasibility verdict only and emits no PPS bytes, registers, or AUX transactions.

## Scope and public derivations

**[A]** Inputs are a progressive mode (`width`, `pixel_clock_khz`, `uncompressed_bpp`), a DP link (`dp_link_model::LinkRate`, lane count, `fec_supported`), the clean-room `DscCaps` codec from `nv_win_abi::rm_display_ctrl`, and the caller-pinned single format bit for the required format. Verdicts are `UncompressedFits`, `DscRequiredFeasible(DscSelection)`, or `Infeasible(reason)`. Uncompressed feasibility is checked first and ignores sink caps, so existing uncompressed matrix results do not change when DSC caps are absent or zero.

**[A]** Uncompressed payload uses `dp_link_model::required_mbps`; raw DP1.x capacity uses `available_mbps` (8b/10b). DSC uses the VESA DSC 1.2a `bits_per_pixel` 10-bit fixed point with four fractional bits (1/16 bpp steps, minimum 6.0 bpp, PPS maximum 63.9375 bpp), slice width `ceil(width / slices)`, and per-slice CBR chunk `ceil(bits_per_pixel * slice_width / 8)` bytes (DSC 1.2a §3.9, §4.1, §4.2.2). Required Mbps uses the active-width-as-clock convention of `required_mbps` and rounds up.

**[A]** VESA DP 1.4a §2.7 requires FEC whenever DSC is enabled. The model applies the public RS(254, 250) FEC symbol overhead from §2.2.1.4.2: 1537 overhead symbols per 64000 data symbols for both 1-lane and 2/4-lane spans (`64000 / 65537`, truncated). FEC capacity is zero if the multiplication overflows.

## Fail-closed rules

**[A]** Bad lane counts, zero clocks/widths/bpp, or width > 16-bit PPS picture width return `InvalidLink`/`InvalidMode`. When DSC is needed, a sink without `supported`, any zero capability field, a zero or multi-bit `format_mask`, a requested format bit that is not a single matching bit, or a link without FEC refuses instead of picking a format or assuming capability. The model considers candidate slice counts 1/2/4/8/16 up to `min(max_slices, width, 16)` and selects the highest feasible 1/16-bpp at the fewest slices, or `InsufficientBandwidth` if even 6.0 bpp cannot fit.

## Tests

**[V]** Hand-built oracles cover the uncompressed-fits regression (1080p60 on HBR2x1, 4K60 on HBR2x4/HBR3x4), 4K60 on HBR3x2 selecting `slice_count=1`, `bpp_x16=340`, `required_mbps=12623` against post-FEC capacity `12656`, synthetic 1280-wide 100 MHz/HBRx1 selecting `bpp_x16=337`, FEC ratio spot checks, slice/chunk math, every fail-closed reason, slice caps/narrow widths, determinism, and a 500-case LCG fuzz over all inputs.

## UNVERIFIED / open questions

- **OPEN:** `DscCaps.format_mask` bit positions and chroma-subsampling bit meanings are UNVERIFIED beyond the codec layout. The planner keeps the mask opaque and requires the caller to pin one format bit (intended for progressive RGB 4:4:4); 4:2:2/4:2:0 amplification (DSC `bits_per_pixel` doubled for native 4:2:2/4:2:0) is not guessed and must be added only with pinned sink semantics.
- **OPEN:** `DscCaps.bpp_precision`, `line_buf_kb`, `rate_buf_kb`, and `line_buf_depth` numeric semantics are UNVERIFIED against silicon; the planner only requires them nonzero. Rate/line-buffer sizing and a sink-derived maximum bpp cap are not modeled.
- **OPEN:** Panel-mandated slice counts and DPCD max-slice-width/slice-capability bitmap decoding are not in `DscCaps`; the planner uses a conservative power-of-two ceiling and picks the minimum slice count.
- **OPEN:** MST bandwidth sharing (D7) and down-spread/ref-clock margin are out of scope; this planner models one SST stream with mandatory FEC. UHBR 128b/132b links are not modeled (`LinkRate` is DP1.x only).
- **OPEN:** The suggested `modeset_matrix_model` additional feasibility column is not wired in this unwired slice; adding it with an unsupported `DscCaps` default must keep every existing uncompressed feasibility result unchanged.
- **[A]** No PPS construction, slice-height derivation, FEC configuration writes, or hardware programming exists here; those remain gate-5-blocked.
