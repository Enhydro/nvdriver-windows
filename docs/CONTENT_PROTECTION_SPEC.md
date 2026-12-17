# Content protection spec: OPM, HDCP, DisplayID, and ELD ([A])

**[A]** Static analysis only. No VM execution, no hardware execution, no
cargo or build run. Base tree: `53cb4966`. Sources are public Microsoft
Learn WDK/display docs, the public VESA DisplayID 2.0 release summary,
and clean-room files already in this repository. No proprietary NVIDIA
code, headers, binaries, or firmware were read. HDCP keys, certificates,
SRM payloads, and licensed HDCP material are **not** in scope and no
value of that kind appears here. **[A]**

## Verdict for today: claim nothing, answer not-supported

**[A]** nvdriver-windows must not claim Output Protection Manager (OPM)
support, HDCP link protection, or analog copy protection until a real
implementation exists behind an explicit gate. The honest answer today
is *not supported*, expressed at the correct layer for each request (see
the tables below). A `STATUS_SUCCESS` with no effect is the one
answer this spec forbids: protected video would play over an
unprotected link while every caller believes it is protected. **[A]**

**[A]** Current code is mostly honest by absence (no OPM interface is
registered and no caps bit is set), with three exceptions that the
ranked steps in §7 must close: the analog-copy-protection DDI returns
success as a no-op, the ELD encoder can set a `support_hdcp` bit that
no gate controls, and the core `hdcp.rs` model can report an
"authenticated" head with no link behind it. **[A]**

## 1. Naming map: there is no `DxgkDdiGetCertificate…` DDI table entry

**[A]** In the WDDM miniport contract, OPM is not a set of slots in
`DRIVER_INITIALIZATION_DATA`. `dxgkrnl` retrieves it by calling the
miniport's `DxgkDdiQueryInterface` with `GUID_DEVINTERFACE_OPM`
(`BF4672DE-6B4E-4BE4-A325-68A91EA49C09`), version
`DXGK_OPM_INTERFACE_VERSION_1`, and receives a `DXGK_OPM_INTERFACE`
struct of function pointers. If the driver does not support OPM,
`DxgkDdiQueryInterface` must return `STATUS_NOT_SUPPORTED`. URLs:
<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/supporting-output-protection-manager>,
<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/retrieving-the-opm-ddi>,
<https://learn.microsoft.com/en-us/windows-hardware/drivers/install/guid-devinterface-opm>,
<https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_query_interface>.
**[A]**

**[A]** The nine OPM interface functions are: `DxgkDdiOPMGetCertificateSize`,
`DxgkDdiOPMGetCertificate`, `DxgkDdiOPMCreateProtectedOutput`,
`DxgkDdiOPMGetRandomNumber`, `DxgkDdiOPMSetSigningKeyAndSequenceNumbers`,
`DxgkDdiOPMGetInformation`, `DxgkDdiOPMGetCOPPCompatibleInformation`,
`DxgkDdiOPMConfigureProtectedOutput`, and
`DxgkDdiOPMDestroyProtectedOutput`. The certificate pair is the answer
to the "`DxgkDdiGetCertificate…`" wording in the task: the real names
carry the `OPM` infix and are reached only through the query-interface
handshake above. URL:
<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/supporting-output-protection-manager>.
**[A]**

**[A]** Likewise there is no separate `DxgkDdiQueryHdcp` /
`DxgkDdiEnableHdcp` pair in the modern WDDM contract. "Query HDCP
state" is `DxgkDdiOPMGetInformation` (supported protection types,
current/actual protection level, connected HDCP device information);
"enable HDCP" is `DxgkDdiOPMConfigureProtectedOutput` with the
`DXGKMDT_OPM_SET_PROTECTION_LEVEL` GUID and an
`DXGKMDT_OPM_HDCP_PROTECTION_LEVEL` value; "set the revocation list"
is the same configure call with the HDCP SRM-version setting. URLs:
<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/retrieving-information-about-a-protected-output>,
<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/setting-the-protection-level-for-a-protected-output>,
<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/configuring-a-protected-output>.
**[A]** Any future code or comment that names a standalone Query/Enable
HDCP DDI for this driver is describing a surface that does not exist;
it must be rewritten in OPM terms before review. **[A]**

## 2. What a supporting miniport must do (the contract we defer, not fake)

**[A]** *Discovery.* `DxgkDdiQueryInterface` is called at
`PASSIVE_LEVEL` and should be pageable. For an unsupported interface
it returns `STATUS_NOT_SUPPORTED` so the OS can pass the query onward.
URL:
<https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_query_interface>.
**[A]**

**[A]** *Certificates.* `DxgkDdiOPMGetCertificateSize` and
`DxgkDdiOPMGetCertificate` return the OPM, COPP, or UAB certificate
and its size. The documented not-supported returns are
`STATUS_GRAPHICS_OPM_NOT_SUPPORTED`,
`STATUS_GRAPHICS_COPP_NOT_SUPPORTED`, and
`STATUS_GRAPHICS_UAB_NOT_SUPPORTED` (unsigned license agreement,
non-compliant hardware, or detected tampering), plus optional
`STATUS_GRAPHICS_PVP_HFS_FAILED`. Both should be pageable. URLs:
<https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_opm_get_certificate_size>,
<https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_opm_get_certificate>.
**[A]** This driver has no OPM/COPP/UAB certificate and must never
synthesize one: a fabricated certificate is a false cryptographic
claim, not a stub. **[A]**

**[A]** *Protected outputs.* `DxgkDdiOPMCreateProtectedOutput` creates
one protected output per physical connector and returns
`STATUS_GRAPHICS_OPM_SPANNING_MODE_ENABLED` /
`STATUS_GRAPHICS_OPM_THEATER_MODE_ENABLED` when the target spans
multiple connectors. URL:
<https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_opm_create_protected_output>.
**[A]**

**[A]** *Authenticated channel.* `DxgkDdiOPMGetRandomNumber` and
`DxgkDdiOPMSetSigningKeyAndSequenceNumbers` establish the per-output
random number, sequence numbers, and signing key; configure and get-
information calls then verify the OMAC and sequence number, increment
the stored sequence, and echo the random number back. URLs:
<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/using-the-opm-ddi>,
<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/configuring-a-protected-output>,
<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/retrieving-information-about-a-protected-output>.
**[A]** Until that channel exists, no configure/get-information call
can be answered honestly at all — which is why the gate is at
query-interface time, not per-request. **[A]**

**[A]** *Protection-level semantics.* A supporting driver reports, per
connector, the highest-precedence level across its protected outputs
for each type (ACP, CGMS-A, HDCP, DPCP), starting from the OFF level
(`DXGKMDT_OPM_HDCP_OFF` for HDCP), and enables redistribution control
if any output requires it. URL:
<https://learn.microsoft.com/en-us/windows-hardware/drivers/display/determining-the-protection-level-for-a-physical-output>.
**[A]** Reporting `HDCP_ON` without an authenticated, encrypted link
violates this algorithm; reporting OFF is honest only when the driver
also refuses to create protected outputs (see §3). **[A]**

## 3. Honest answers today, per surface

**[A]** The full-WDDM table reserves the `QueryInterface` /
`ControlEtwLogging` slots as null (`kernel-wddm/src/dxgk.rs:924`), and
`DriverInitializationData::init_in_place` never assigns a query-
interface handler (`kernel-wddm/src/dxgk.rs:1381` onward, assignments
through the set-target block). The display-only (`KMDDOD`) table
defines slot 14 as `QUERY_INTERFACE`
(`kernel-wddm/src/dxgk/kmdod.rs:64`) but `init_table` never assigns it
(`kernel-wddm/src/dxgk/kmdod.rs:179` onward). By absence, `dxgkrnl`
currently finds no OPM interface — honest, but unauditable: nothing
logs the query and nothing distinguishes "driver refused OPM" from
"driver forgot the slot". Ranked step 2 replaces absence with an
explicit handler. **[A]**

| Surface | Must claim today | Must not claim | Honest return |
|---|---|---|---|
| OPM query-interface | nothing | any OPM function pointer | `STATUS_NOT_SUPPORTED` |
| Certificate size / certificate | no certificate exists | size, bytes, or success | unreachable today; if ever seated alone: `STATUS_GRAPHICS_OPM_NOT_SUPPORTED` |
| Create/configure/get-info protected output | no protected outputs | a handle, a level, HDCP on/off state | unreachable today; never `STATUS_SUCCESS` |
| HDCP query / enable (OPM terms) | no HDCP link protection | authenticated/encrypted state | unreachable today; never success |
| `DxgkDdiSetTargetAnalogCopyProtection` | no analog protection programmed | — | **fix required**: today returns success (see below) |
| ELD `support_hdcp` bit | HDCP not enabled by this driver | sink/link HDCP capability as fact | bit must be 0 at the KMD seat |

**[A]** The one live dishonesty is
`dxgk_ddi_set_target_analog_copy_protection`, registered at slot 122
(`kernel-wddm/src/dxgk.rs:1150`, assignment at
`kernel-wddm/src/dxgk.rs:1470`) whose body is a bare
`NtStatus::SUCCESS` no-op (`kernel-wddm/src/dxgk.rs:8013`). The
sibling `dxgk_ddi_set_target_content_type` has the same shape
(`kernel-wddm/src/dxgk.rs:8006`) but content type is not a protection
claim; analog copy protection (CGMS-A / Macrovision-class signalling
on analog outputs) is. `docs/DDI_STUB_TRIAGE.md:37` already lists this
handler among benign-lying no-ops and `:61` calls it "rarely called" —
rare is not never, and a success return here is a protection lie.
Ranked step 3 fixes the return value; OPEN-1 records the residual
question of whether `dxgkrnl` tolerates `STATUS_NOT_SUPPORTED` from
this DDI on analog targets or only on digital ones. **[A]**

## 4. Caps rules

**[A]** `DXGK_DRIVERCAPS` has no OPM or HDCP capability field: the
public struct is HighestAcceptableAddress, allocation/pointer limits,
presentation/flip/scheduling/VidMm caps, engine topology,
`WDDMVersion`, preemption caps, and the `Support*` booleans
(`SupportNonVGA`, `SupportDirectFlip`, `SupportMultiPlaneOverlay`,
and peers) — none of which asserts content protection. URL:
<https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_drivercaps>.
**[A]** Rule C1: no caps field may be repurposed to imply protection;
zero-filled/unmentioned fields are the correct claim. **[A]**

**[A]** Rule C2: `fill_driver_caps_baseline` zero-fills the whole
buffer first (`out.fill(0)`) and then writes only enumerated fields
(address ceiling, slots, pointer size, flip/scheduling/VidMm caps,
topology, `WDDMVersion = 0x2600`, preemption granularity,
`SupportNonVGA`, `SupportSurpriseRemoval`) — no protection-adjacent
field is set (`src/nvidia/src/rmapi/mod.rs:1862`). The display-only
path does the same shape (`WDDMVersion = v1`, everything else zero)
at `kernel-wddm/src/dxgk/kmdod.rs:98` (`:138` fill, `:148` version).
Both stay as-is; a pin test (ranked step 1) locks the zero regions
so a future edit cannot smuggle a claim in. **[A]**

**[A]** Rule C3: protection capability lives in the OPM interface and
in per-connector answers, never in caps. Therefore caps must not
gate OPM calls in our code, and no `DisplayDriverCapsExt` bit
(currently answered as a zeroed word, `kernel-wddm/src/dxgk.rs:4082`)
may be described as enabling HDCP. **[A]**

**[A]** Rule C4: the user-mode `DDICONTENTPROTECTIONCAPS` surface is
out of scope for this spec and has no consumer in the tree at
`53cb4966` (no matches under `src/` or `kernel-wddm/src/`); if a UMD
lane later adds it, its rules must be written before it is wired,
not inferred from the KMD rules above. **[A]**

**[A]** Rule C5: connector truth bounds everything. A protection
claim is only meaningful per physical connector (HDMI/DP/DVI-class
digital outputs for HDCP; analog outputs for ACP/CGMS-A). Until the
child-descriptor path publishes a connector technology this driver
stands behind, even a future OPM implementation must answer
per-connector OFF/not-supported rather than blanket ON. **[A]**

## 5. What the existing `hdcp.rs` model is — and is not

**[A]** `src/nvidia/src/gpu/display/hdcp.rs` is a pure state model
ported from the Linux-side clean-room core: `HdcpVersion`
(None/1.x/2.2) at `:8`, four `HdcpHeadSession` slots at `:15`,
`load_decrypted_keys` at `:49`, and `authenticate_head` at `:57` whose
only HDCP-1.x check is the BKSV popcount-equals-20 rule at `:68`.
It is exercised by unit tests (`hdcp.rs:92`, head-range refusal) and
by the deterministic fuzz oracle in
`src/nvidia/tests/fuzz_coverage_closers.rs:713`, and it is embedded
in the display struct (`src/nvidia/src/gpu/display/mod.rs:130`,
reset at `:158`, one test authentication at `:396`). **[A]**

**[A]** It is not a Windows HDCP implementation: it performs no AUX
or DDC transaction, no key exchange, no SRM/revocation handling, no
link encryption programming, and it sets `authenticated: true` /
`encryption_enabled: true` (`hdcp.rs:80`) on the strength of a
popcount. `src/nvidia/src/gpu/display/dp_link_model.rs:623` already
says the same from the link side ("CP re-auth lives in the HDCP path,
out of scope here"). Rule H1: nothing in the KMD may call
`authenticate_head` (or read `keys_decrypted`) as evidence for an OPM
or ELD answer; the model may only be used as an offline state-machine
oracle in tests until a real, gated link implementation exists.
Rule H2: no key material may be added to this model to make it
"real" — keys are out of scope for this repository lane entirely.
**[A]**

## 6. DisplayID extensions and ELD / HDMI audio

### DisplayID (tag `0x70`): detect, checksum, skip — contribute nothing

**[A]** `docs/EDID_PARSER.md:29` states the current contract: the
DisplayID extension is "detected, checksum-validated, and returned as
`DisplayIdUnsupported` so the caller can skip it safely; it is
documented UNSUPPORTED and contributes no modes", and `:62` repeats
that payload decode is intentionally absent. The code matches:
`DISPLAYID_TAG = 0x70` (`src/nvidia/src/gpu/display/edid.rs:22`), the
`Extension::DisplayIdUnsupported` variant (`edid.rs:650`), and the
dispatch that checksum-validates then returns version-only
(`edid.rs:662`). Public context: DisplayID 2.0 is VESA's successor
display-identification standard to EDID for modern panels and
connectivity (VESA release summary:
<https://vesa.org/featured-articles/vesa-rolls-out-displayid-version-2-0-standard-to-optimize-plug-and-play-connectivity-for-leading-edge-displays/>).
**[A]**

**[A]** Spec rules for DisplayID handling in this driver: (D1) keep
detect-and-skip; never synthesize a mode, native timing, or audio
capability from an unparsed DisplayID block. (D2) A bad DisplayID
checksum still fails the block (`edid.rs:663`) — skipping is for
valid-but-unsupported, not for corrupt. (D3) DisplayID contributes
nothing to ELD: no SADs, speaker allocation, or monitor name may be
sourced from it until a decoder exists (see OPEN-3). (D4) a
DisplayID-only sink (no usable base/CTA modes) is reported as a sink
with no modes through the existing bounded mode list, not as a
guessed mode — `docs/EDID_PARSER.md:33` bounds that list at 64
deduplicated entries from base/CTA sources only. (D5) when the KMD
seat lands, count DisplayID skips in klog so a modeset failure on
such a sink is diagnosable; the parser stays pure and alloc-free.
**[A]**

### ELD for HDMI audio: capabilities yes, HDCP claim no

**[A]** The ELD path is a pure encoder: `EldInputs` (connector,
`support_hdcp`, `support_ai`, speaker bitmap, SAD count) at
`src/nvidia/src/gpu/display/hdmi_audio_model.rs:358`, SAD parsing
from CTA audio blocks at `:319`, and `encode_eld` at `:378` which
packs `support_hdcp` into bit 3 of header byte 3 (`:446`). The model
doc already labels exact HDA bit packing UNVERIFIED and the RM ELD
control symbolic-only (`docs/HDMI_AUDIO_MODEL.md:36`, `:60`). No
kernel caller of `encode_eld` exists at `53cb4966`, so today the bit
is never emitted — but nothing prevents a future seat from passing
`support_hdcp: true` (the test fixture does:
`hdmi_audio_model/tests.rs:128`). **[A]**

**[A]/[V]** WI-11 Phase A status (landed with `impl15-pins` + the WI-11
crate wiring): `EldInputs::for_kmd` hard-forces `support_hdcp = false`
and `encode_eld` clamps header byte 3 bit 3 clear for raw inputs too;
the fixture was flipped and the HDCP-bit-zero property is asserted in
unit + fuzz tests. No kernel ELD emit seat exists yet (Phase B/C).

**[A]** Spec rules: (E1) the KMD seat must pass `support_hdcp = false`
unconditionally until an OPM/HDCP implementation is gated on; the ELD
advertises sink audio capabilities (SADs, speaker allocation, name)
to the HDA audio function and must not assert link encryption this
driver does not perform. (E2) CTA-sourced SAD/speaker data is the
only ELD audio source today — `edid.rs` exposes no audio descriptors
and the model re-reads CTA blocks bounds-checked
(`docs/HDMI_AUDIO_MODEL.md:34`). (E3) DisplayID audio, if ever
decoded, must clear OPEN-3 first; DSC-audio and multi-stream ELD are
already declared out of scope (`docs/HDMI_AUDIO_MODEL.md:62`).
(E4) flipping `support_hdcp` later requires both a real HDCP link
path and a per-connector capability source — the bit alone is not
evidence of either. **[A]**

## 7. Current-code map at `53cb4966` and ranked offline-provable steps

**[A]** Map (all `[A]` static reads at the base tree): full-WDDM
query-interface slot reserved-null `kernel-wddm/src/dxgk.rs:924`;
table init `kernel-wddm/src/dxgk.rs:1381`; slot 122 registration
`kernel-wddm/src/dxgk.rs:1470`; analog handler no-op success
`kernel-wddm/src/dxgk.rs:8013`; caps baseline
`src/nvidia/src/rmapi/mod.rs:1862`; KMDDOD caps
`kernel-wddm/src/dxgk/kmdod.rs:98`; KMDDOD slot 14
`kernel-wddm/src/dxgk/kmdod.rs:64`; HDCP model
`src/nvidia/src/gpu/display/hdcp.rs:1`; EDID DisplayID dispatch
`src/nvidia/src/gpu/display/edid.rs:645`; ELD encoder
`src/nvidia/src/gpu/display/hdmi_audio_model.rs:358`. **[A]**

| Rank | Step (offline-provable, no VM/GPU) | Proof |
|---|---|---|
| 1 | Pin caps honesty: host test asserting `fill_driver_caps_baseline` leaves every non-enumerated region zero and sets no protection-adjacent field; same for KMDDOD caps writer | unit test over the baseline buffer |
| 2 | Register an explicit `DxgkDdiQueryInterface` (both tables) returning `STATUS_NOT_SUPPORTED` for `GUID_DEVINTERFACE_OPM` and unknown GUIDs, with klog of GUID/version; keep slot otherwise null-behavior | host test of GUID dispatch; static check both init paths assign it |
| 3 | Analog handler: return `STATUS_NOT_SUPPORTED` (subject to OPEN-1) plus klog, replacing bare success at `dxgk.rs:8013` | unit/static assert on handler body; DDI-stub triage update |
| 4 | ELD seat rule: KMD-side constructor for `EldInputs` hard-forces `support_hdcp = false`; encoder test asserts bit 3 clear for all inputs | host test over `encode_eld` |
| 5 | DisplayID observability: klog counter at the KMD EDID-validate seat (parser stays pure); test vector DisplayID-only sink yields zero DisplayID-sourced modes | existing DisplayID test vector + counter assert |
| 6 | Guard the core model: doc-comment + naming pin that `hdcp.rs` results never feed OPM/ELD answers (rule H1); keep fuzz oracle as state-machine-only | fuzz suite green; grep gate in review |
| 7 | Docs index entry (this file, via `AGENTS.md`) | `tools/audit_docs_index.py --orphans` prints nothing |

**[A]** Steps 1–6 are code steps for their owning lanes; this spec
lands none of them. Each is provable offline precisely because the
honest answer today is a refusal, and refusals can be pinned without
hardware. **[A]**

## 8. OPEN questions

**[A]** OPEN-1: does `dxgkrnl` require `STATUS_SUCCESS` from
`DxgkDdiSetTargetAnalogCopyProtection` on analog targets (modeset
aborts otherwise), or is `STATUS_NOT_SUPPORTED` tolerated? Needs a
public-contract answer or a VM observation before step 3 changes the
return. OPEN-2: with the query-interface slot null, does `dxgkrnl`
treat OPM as absent cleanly on both the full-WDDM and KMDDOD paths,
or must the slot be registered to avoid a failed-start path? (Step 2
assumes explicit refusal is at worst equivalent; verify before
landing.) OPEN-3: DisplayID 2.0 payload decode (timings, interface,
audio blocks) — which blocks, if any, should this driver ever decode,
and does a pure-DisplayID (non-EDID-container) sink need a descriptor
path change? OPEN-4: should the ELD `support_hdcp` bit track the
*sink's* CTA-advertised capability, the *link's* enabled state, or
stay 0 until both exist — needs an HDA-side public source, not a
guess. OPEN-5: `STATUS_GRAPHICS_OPM_NOT_SUPPORTED` vs
`STATUS_NOT_SUPPORTED` granularity if a future partial OPM (e.g.
certificate-less information query) is ever seated — currently moot
because nothing is seated. OPEN-6: does any in-scope consumer
(Media Foundation OPM session, PlayReady output protection) probe
this KMD before gate 5, and would an explicit refusal change its
fallback path? All OPEN items are `[A]` design questions; none is
answered by this doc. **[A]**

## References (every URL cited above)

**[A]**

- <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/supporting-output-protection-manager>
- <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/retrieving-the-opm-ddi>
- <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/using-the-opm-ddi>
- <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/configuring-a-protected-output>
- <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/setting-the-protection-level-for-a-protected-output>
- <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/retrieving-information-about-a-protected-output>
- <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/determining-the-protection-level-for-a-physical-output>
- <https://learn.microsoft.com/en-us/windows-hardware/drivers/install/guid-devinterface-opm>
- <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_query_interface>
- <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_opm_get_certificate_size>
- <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_opm_get_certificate>
- <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_opm_create_protected_output>
- <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/nc-dispmprt-dxgkddi_opm_configure_protected_output>
- <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_drivercaps>
- <https://vesa.org/featured-articles/vesa-rolls-out-displayid-version-2-0-standard-to-optimize-plug-and-play-connectivity-for-leading-edge-displays/>
