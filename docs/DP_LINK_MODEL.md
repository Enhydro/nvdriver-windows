# DP link-training + HPD model (pure logic, no AUX I/O)

**[A]** Static analysis only. No VM execution, no hardware execution. This
doc describes `src/nvidia/src/gpu/display/dp_link_model.rs` (plus
`dp_link_model/tests.rs`), the pure heap-free model of the DisplayPort link
the KMD/GSP drives. The KMD owns every AUX transaction; this module decodes
DPCD bytes, decides the training sequence, picks the link configuration,
and classifies HPD events.

## DPCD register map

**[A]** Receiver caps (`dp.h:12-24` in `linux-nouveau/.../disp/dp.h`):
`DPCD_REV 0x000`, `MAX_LINK_RATE 0x001`, `MAX_LANE_COUNT 0x002`
(count mask `0x1f`, `ENHANCED_FRAME_CAP 0x80`, `TPS3_SUPPORTED 0x40`),
`MAX_DOWNSPREAD/TPS4 0x003` (`TPS4_SUPPORTED 0x80`, `MAX_DOWNSPREAD 0x01`),
`AUX_RD_INTERVAL 0x00E` (low 7 bits, 4 ms per unit per `dp.c:238`).
Link config (`dp.h:27-50`): `LINK_BW_SET 0x100`, `LANE_COUNT_SET 0x101`,
`TRAINING_PATTERN_SET 0x102` (pattern mask `0x0f`), per-lane
`LANE_SET 0x103+n` (swing `0x03`, `MAX_SWING_REACHED 0x04`, pre-emphasis
`0x18`, `MAX_PRE_EMPHASIS_REACHED 0x20`). Status (`dp.h:53-77`):
`LANE_STATUS 0x202/0x203` (per-lane CR/EQ/symbol-lock nibbles),
`LANE_ALIGN_STATUS 0x204` (`LINK_STATUS_UPDATED 0x80`,
`INTERLANE_ALIGN_DONE 0x01`), adjust request `0x206/0x207`. Power
(`dp.h:83-86`): `SET_POWER 0x600` (mask `0x03`, D0 `0x01`, D3 `0x03`).
UNVERIFIED against the checked-out tree: sink-count/IRQ-vector addresses
(`0x200/0x201`) and the downstream-port-count address (VESA DP HPD-IRQ and
Rx-cap sections only). **[A]**

## Training state machine

**[A]** `run_training` is pure over injected `StatusSample`s (AUX results):
clock recovery (pattern 1) until all active lanes report CR_DONE, then
channel EQ (pattern 2) until EQ_DONE + symbol lock + interlane align, then
pattern 0 and `Done`. Retry limits: 5 iterations at the same voltage swing,
immediate fallback when a failing lane reports max swing reached, 5 EQ loops.
Fallback policy: CR failure lowers the rate at the same lanes
(HBR3->HBR2->HBR->RBR), restarting at the max rate with fewer lanes
(4->2->1) below RBR; EQ failure reduces lanes at the same rate, lowering
the rate only at 1 lane; total exhaustion yields `LinkFailed`. Every step
emits the KMD's ordered ops (`WritePattern`, `WriteLaneSet` with
voltage-swing/pre-emphasis, `WaitUs` from the AUX interval, `ReadStatus`,
`Fallback`). No I/O happens here. **[A]**

## Bandwidth math

**[A]** Required payload without DSC: `pclk_khz * bpp / 1000` Mbps.
Available DP1.x payload: `rate * lanes * 8/10`. `choose_link` returns the
minimal sufficient `(rate, lanes)` — fewest lanes first, then lowest rate —
or `None`. UHBR 128b/132b coding is out of scope (UNVERIFIED here), so UHBR
sinks train at DP1.x rates in this model. Example: 1080p60 fits small
configs; 4K60 needs HBR2 x4 and is impossible on RBR x1. **[A]**

## HPD / short-pulse IRQ

`LongPulse` always means `Reprobe` (re-read DPCD caps + EDID). A short pulse
with `link_status_updated` (from the `0x204` read) means `Retrain` at the
live config. Automated-test and CP-only IRQs and idle pulses mean `Ignore`
— CP re-auth lives in the HDCP path, out of scope. Exact short-pulse rule
(bit positions per open `dpcd.h:625-646` / `nvtiming.h:5122-5131`, vector
`0x201` bit1 automated-test `0x02`, bit2 CP `0x04`): a vector containing
the automated-test bit is always `Ignore`; a CP-only vector (exactly the
CP bit, no other bits) is `Ignore`; otherwise `link_status_updated`
decides (`Retrain` if set, else `Ignore`). So CP combined with any other
bit follows the link-status rule, while automated-test combined with any
other bit stays `Ignore`. **[A]**

## Tests

**[A]** Hand-built `[A]` vectors: HBR2 1080p60 and HBR3 4K60 first-try
success, CR failure to a lower rate, EQ failure to fewer lanes, all-fail to
`LinkFailed`, 4K60-impossible-on-RBR-x1 bandwidth checks with a
`mode_list.rs` VIC-16 cross-check, truncated DPCD at every length failing
closed, HPD rule table, and byte-identical determinism via `encode_log`.
**[A]**

## Not verified

- Port-count address and UHBR training are UNVERIFIED as noted above.
  IRQ-vector bit positions are verified against the open headers cited
  in the HPD section. **[A]**
- The fallback order (rate-first for CR, lanes-first for EQ) is a documented
  policy choice, not a stock-trace proof; retune against a trace if the KMD
  lead captures one.
- LTTPR/repeater handling, DSC, FEC, and MST are out of scope.
- AUX electricals, timeouts, and the GSP-RM transport live with the KMD.
