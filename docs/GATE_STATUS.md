# Gate Status — Real Scanout Effort (GA104)

**Evidence tags:** `[H]` = bare-metal silicon, `[VM]` = disposable VFIO Windows VM (`AGENTS.md`). Every live run below is `[VM]`, never `[H]`; the gate-by-gate acceptance audit and overstatement register are in [GATE_ACCEPTANCE_AUDIT.md](GATE_ACCEPTANCE_AUDIT.md).

Current-state `[A]` snapshot from `HANDOFF.md` §0a156–§0a179 and [EVO_BRINGUP.md](EVO_BRINGUP.md), at `d04c81b`. Full-WDDM #170-lineage builds are loaded in the guest with no scanout yet: the monitor stays dark until gate 5 drives a complete Core modeset and Window flip `[A]` (§0a165). Gate discipline (manual restart, preflight, stop rules) is in [HOST_SAFETY_PREFLIGHT.md](HOST_SAFETY_PREFLIGHT.md); model wiring state is in [MODEL_WIRING_AUDIT.md](MODEL_WIRING_AUDIT.md); the explorer-hang investigation hub is [DWM_HANG_INVESTIGATION.md](DWM_HANG_INVESTIGATION.md).

## Gate ladder

Ladder `[A]` — offline existence, VM evidence, and blockers per gate. The only VM-verified items are the historical gate runs recorded in HANDOFF and the two in-place candidate deploys (§0a177 GetScanLine fix, §0a179 no-fake-vblank), both at gate-file ABSENT with no Explorer result yet `[VM]`. The §0a177/§0a179 headings now carry `[VM]` tags in HANDOFF `[A]`.

| Gate | Exists offline | VM-verified | Blocked / next |
|---|---|---|---|
| 1 — classes/root/caps + readback | `evo_bringup` Classes→RootCaps states; `head_readback` codecs; [GATE1_RM_CONTROL_AUDIT.md](GATE1_RM_CONTROL_AUDIT.md) (read-only verdicts) `[A]` | #165 root alloc `0xc670` status 0, caps `0x24` `[VM]`; #170 readback: supported mask `0x7f00`, connected `0x800` only, DFP flags link NONE `[VM]` (§0a169) | `GET_ACTIVE` returns `0x1f` on all heads (not the documented empty-head result) `[VM]` — semantics unresolved, see defects |
| 2 — channel alloc, no UPDATE | `evo_bringup` RegisterPushBuffers→AllocChannels states `[A]` | #165 and repeated on #170: Core PB + `NVC67D` status 0, Window PB + `NVC67E` status 0, PUT/GET `0/0`, no method submitted `[VM]` (§0a170–§0a171) | Alloc itself is not blocked; notifier/completion evidence belongs to gate 5 |
| 3 — NOP kick + interlock | `evo_ring` kick bookkeeping; `hw_gate` kick interlock model `[A]` | #166 NOP consumed both channels, GET=PUT=4 `[VM]`; #167 interlock pass `EvoSafe a=0` in a VFIO VM `[VM]` (§0a159; `GATE_ACCEPTANCE_AUDIT.md` O2) | Evidence limit stands: GET==PUT only, no notifier completion `[A]` |
| 4 — bare UPDATE kick | Diagnostic only; superseded by the interlocked sequence in [EVO_BRINGUP.md](EVO_BRINGUP.md) `[A]` | #167: both channels consume NOP+UPDATE, GET=0xc `[VM]`; user reports the 3070 monitor then stops showing an image `[O]` (§0a160) | Do not repeat bare UPDATE: with no head/window state it latches "nothing active" `[A]` |
| 4a — DP training | `dp_link_model` bounded AUX DPCD planner; [FIRST_MODESET_MODEL.md](FIRST_MODESET_MODEL.md) scripted-DPCD rehearsal; gate-4a plan in [EVO_BRINGUP.md](EVO_BRINGUP.md) `[A][V]` | None — gate 4a has not run `[A]` | Panel link is untrained (see below); needs approved run after `GET_ACTIVE` semantics are resolved |
| 5 — interlocked first modeset | `evo_bringup` NotifiersArmed→Complete sequence; `vblank_notify_model` offline design `[A][V]` | None — gate 5 has not run; refused on #170 readback `[VM]` (§0a167) | Blocked by 4a (trained link) plus notifier slots, resident surface, and SOR assignment readback `[A]` |

Candidate deploys `[VM]` (deployment only, no gate run, no Explorer result):

- GetScanLine self-deadlock fix deployed in place (§0a176–§0a177): hashes matched, service Running, gate/kick files absent, boot marker unchanged; Explorer absent at sign-in, so no post-sign-in result exists `[VM]`.
- No-fake-vblank / `QueryCurrentFence` candidate deployed in place (§0a178–§0a179): hashes matched, gate/kick absent, no restart; Explorer still absent at sign-in — its post-sign-in hang has not been retested `[VM]`.

## Panel and link state

Panel `[A]` state from the #170 gate-1 readback (§0a169–§0a170):

- Connected display is `displayId 0x800`, DFP on SOR, protocol DP-A (`0x8`) `[VM]`.
- `DFP_GET_INFO` flags `0x0208001b`: DisplayPort signal, HDMI capable false, link-BW code 4 (8.10 Gbps, HBR3), link NONE — the link is untrained `[VM]`.
- Supported mask `0x7f00` with connected mask `0x800` only; EDID preferred timing 1920×1080@60 `[VM]`.
- A future modeset needs bounded AUX DPCD link training first (gate 4a); UPDATE stays DENY until then `[A]`.

## Known defects

Defects `[A]`, each with its evidence class:

- **Slow guest restart (~9m11s).** The gate-2 restart on #170 completed 9m11s after the shutdown command, past the 8-minute poll budget; the inline poll script reported `not down` while the restart was still in flight `[VM]` (§0a171). Poll logic must key on the guest boot marker (command accepted / shutdown observed / new boot observed / deadline expired) and must not retry or reset on deadline expiry `[A]`.
- **`GET_ACTIVE` returns `0x1f` on all heads.** On #170 the gate-1 `EvoHead` path encodes the full 20-byte `NV0073_CTRL_SYSTEM_GET_ACTIVE_PARAMS` into a 64-byte buffer and still returned RM status `0x1f` on all heads `[VM]` (§0a167, §0a169) — not the documented empty-head result (`NV_OK` + displayId 0) `[A]`. The residual cause is UNVERIFIED `[A]`; the params-offset suspect and the offline artefact that would close it are tracked in [GATE_ACCEPTANCE_AUDIT.md](GATE_ACCEPTANCE_AUDIT.md) G1-B1. The earlier "16-byte boot-probe buffer" claim was not reproducible on current `main` (the encoder is 20 bytes at `ampere.rs:1984`–`2007`; line 2464 is a scratch-copy loop) and has been removed — see audit O3/O4.
- **Shutdown hang on #169.** Windows shutdown/restart hung ~4 min with the full-WDDM #169 driver (QAI poll flood is the recorded suspect) `[VM]` (§0a163 finding). One timed #170 restart did not recur the hang `[VM]` (§0a166) — single sample, root cause still open `[A]`.
- **No scanout.** Full-WDDM present writes no VRAM to the monitor yet; blank screen on the 3070 is the expected state until gate 5, not a hang signal by itself `[O]` (§0a165).

## Blocked / next

Next `[A]` steps, in order:

1. Resolve `GET_ACTIVE` semantics offline (call ordering / object lifetime; EVO_BRINGUP Gate 4a step 1) — do not treat `0x1f` as an active head `[A]`.
2. Gate 4a: bounded AUX DPCD DP training via the DP planner, then read back trained link + SOR assignment for `0x800` `[A]`.
3. Gate 5: complete interlocked Core+Window modeset through `evo_bringup` (`arm_notifiers`, then interlocked kick) with notifier FINISHED on both channels, then independent latch/VBlank observation `[A]`.
4. Explorer hang: read the discriminating counters from the next signed-in boot (see [DWM_HANG_INVESTIGATION.md](DWM_HANG_INVESTIGATION.md)) before claiming the deployed candidates changed anything `[A]`.
5. Before any future run: fix the restart-poll state logic (known defect above) and keep the manual-restart + preflight discipline `[A]`.
