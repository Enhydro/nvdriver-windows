//! Offline completable-flip proof: cross-model sequence + sim oracle (`[V]`
//! host/core only; no VM, no hardware).
//!
//! One deterministic scenario walks a token through the landed core
//! contracts with a fake publisher/executor:
//!
//! registration (`plan_registration_backing` + `register_buffer`) ->
//! `submit_with_head` (`became_head`) -> program-ahead (fake executor:
//! Core/Window ring append, adjacent Core-then-Window PUTs, bounded GET
//! sampling, both FINISHED records, `note_program_accepted`) -> simulated
//! hardware vblank + notifier snapshot (`Finished`, fresh `PRESENT_COUNT`)
//! -> `on_hardware_vblank` -> `NotifyVsync` + `Complete{Flipped}` exactly
//! once -> next-head `ProgramFlip` -> token fence advances in its own
//! space -> second flip completes in order.
//!
//! Negative legs live in the same suite: publish refusal at submit-ahead
//! (`Complete{Cancelled}`, never `Flipped`, B5-shaped mapping),
//! `PutUncertain`/`HoldForQuiescence` retain `PendingAck` (no ack, no
//! refusal, no completion), wrong proven address shed, equal-timestamp
//! duplicate shed, replayed `Finished` count shed (`StaleNotifier`),
//! accepted-at-drain `FailedHonest`, stop/TDR drains exactly once, stale
//! binding generation shed (`StaleBinding`), and gate deny at every core
//! seat (zero completions, frozen counters).
//!
//! Citations: `docs/STAGE_B_FLIP_WIRING_PLAN.md` §7 and §11.2-§11.6,
//! `docs/FLIP_CHAIN_MODEL.md` (CP-1/CP-2/CP-3, G5-2 integration, UNVERIFIED
//! list), `docs/C4_PROGRAMFLIP_SEAT.md` §5 failure table and §9 pins,
//! `docs/PROOF_READINESS_SEAM.md` §3-§4, `docs/G5_7_DESIGN_RULINGS.md`
//! Ruling 1 (PRESENT_COUNT proof comparison) and Ruling 4 (binding
//! generation), and `docs/ACTIVATION_FAILURE_AUDIT.md` B5.
//!
//! Assumptions under test (modeled, NOT hardware facts; open-source answers
//! per `src-2-open-source-answers.md`, everything else stays OPEN):
//! - `PRESENT_COUNT` layout (dword0 bits 7:0, `FIELD` bit 8, `FLIP_TYPE`
//!   bit 9, `STATUS` bits 31:30; timestamp dwords 2/3) is header-verified
//!   from `open-gpu-kernel-modules/.../class/clc67d.h:34-54` (OGKM MIT;
//!   same at `clca7d.h:34-54`; Nouveau `.../class/clc37d.h:30`, GPLv2 tree
//!   with MIT-style per-file notice). The production rule (advance
//!   step/wrap/reset on re-arm) is NOT found in open sources
//!   (`nvkms-sync.c:133-134` OGKM MIT parses it only); this suite models an
//!   advancing count per modeled `Finished` snapshot as the Ruling 1 test
//!   assumption, not a hardware fact. Open-code-proven stale defense is
//!   reset-before-update + polling `FINISHED`/`BEGUN`
//!   (`nvkms-sync.c:77-109`, `nvkms-headsurface.c:1896-1919,1990-2004`
//!   OGKM MIT; Nouveau `dispnv50/corec37d.c:82-101`).
//! - Modeled `Finished` records come from `finished_notifier_record` and
//!   use that header-verified layout.
//! - Core-then-Window publication adjacency is the orchestrator default
//!   ruling under test, not a proved Windows fact: NVKMS kicks Core first
//!   (`nvkms-evo3.c:3101,3118` OGKM MIT) while Nouveau updates Window then
//!   Core (`dispnv50/disp.c:2121-2123,2161-2162,2367`, GPLv2 tree);
//!   Windows topology ordering stays probe-required. For a single-window
//!   flip without a WinImm participant, `INTERLOCK_WITH_WIN_IMM` bit 12 is
//!   DISABLE (`clc67e.h:91-93` OGKM MIT; `nvkms-evo3.c:2833-2870`).
//! - The GET read ceiling 8 is this repo's test-contract policy
//!   (`DEFAULT_GET_READ_CEILING_PER_CHANNEL`), NOT a hardware-derived
//!   number: both open drivers keep a 5-dword ring chase pad
//!   (`nvkms-dma.c:32,138` OGKM MIT; Nouveau `dispnv50/disp.c:159-165`).
//!   The barrier answer (fence before each PUT store, none between the
//!   paired PUTs: `nvkms-dma.c:49-65` OGKM MIT) is not exercised by this
//!   pure publisher model.
//! - The `SimGpuDevice` GMMU map validates the backing oracle/registration
//!   plumbing only; scanout fetch is the ISO ctxdma range + `offset>>8`,
//!   not GMMU translation (`nvkms-evo3.c:3748`, `nvkms-utils.h:182-188`
//!   OGKM MIT).
//!
//! Still OPEN (not resolved here): `FLIP_CHAIN_MODEL.md` UNVERIFIED 1-9;
//! C4 §10 probe-required items that remain open (PRESENT_COUNT production
//! rule, Windows UPDATE ordering, arm-time address source, inherited
//! window quiesce, semaphore/value visibility and fence binding beyond
//! caller-owned encoding); real DWM token semantics, scanline truth, and
//! fence-wrap policy. The final `[V]` claim for the completable chain
//! requires the orchestrator's Windows gate at the integration tip
//! (E0152).

#[path = "gate6_flip_completable/b5_mapping.rs"]
mod b5_mapping;
#[path = "gate6_flip_completable/drains.rs"]
mod drains;
#[path = "gate6_flip_completable/gate_deny.rs"]
mod gate_deny;
#[path = "gate6_flip_completable/happy_path.rs"]
mod happy_path;
#[path = "gate6_flip_completable/notifier_staleness.rs"]
mod notifier_staleness;
#[path = "gate6_flip_completable/publish_refusal.rs"]
mod publish_refusal;
#[path = "gate6_flip_completable/publisher_ack.rs"]
mod publisher_ack;
#[path = "gate6_flip_completable/registration.rs"]
mod registration;
#[path = "gate6_flip_completable/stale_binding.rs"]
mod stale_binding;
#[path = "gate6_flip_completable/support.rs"]
mod support;
#[path = "gate6_flip_completable/uncertain_receipts.rs"]
mod uncertain_receipts;
