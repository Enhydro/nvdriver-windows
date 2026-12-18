#!/usr/bin/env python3
"""Pins for the FLIP-4 S1b notifier-binding executor seat.

Normalized-source pins (kernel glue cannot host-test; E0152): the PASSIVE
binding seat maps the 4 KiB record page outside `state_lock`, publishes
`note_notifier_binding` then `note_notifier_mapped` under one lock hold
(F-A3 clear-on-rebind), withdraws first on rebind, clears before unmap,
and keeps the sampler mapped-VA-only with no map token. The S2 executor
sources the record coordinates from executor-stored `core_sync` /
`core_record` (never caller echo) and orders bind -> sampler refresh ->
registration-ready. Exactly one `note_notifier_rearmed` kernel call site
exists in `program_and_ack_head`, ordered re-arm -> seat push -> sampler
-> ack (unreachable today behind deny gates). Behavioral proof remains
the core host tests plus the Windows gate; this pin is `[A]` source
evidence only.
"""

from __future__ import annotations

import re
import sys
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
KERNEL_SRC = ROOT / "kernel-wddm" / "src"
sys.path.insert(0, str(ROOT / "tools"))

from refactor2_logical_sources import is_r2_portion, read_logical_or_raw, read_text_for  # noqa: E402
from source_pin_registry import load_registry, read_logical_source  # noqa: E402


def _read(rel: str) -> str:
    return read_logical_or_raw(ROOT, rel, encoding="utf-8")


def _read_dxgk_logical() -> str:
    return read_logical_source(ROOT, "kernel-wddm/src/dxgk.rs")


def _normalized(text: str) -> str:
    no_strings = re.sub(r'"(?:\\.|[^"\\])*"', '""', text)
    no_comments = re.sub(r"//[^\n]*", "", no_strings)
    no_comments = re.sub(r"/\*.*?\*/", "", no_comments, flags=re.S)
    return re.sub(r"\s+", " ", no_comments).strip()


def _fn_body(normalized: str, name: str) -> str:
    start = normalized.index(f"fn {name}(")
    open_at = normalized.index("{", start)
    depth = 0
    index = open_at
    while index < len(normalized):
        if normalized[index] == "{":
            depth += 1
        elif normalized[index] == "}":
            depth -= 1
            if depth == 0:
                return normalized[open_at + 1:index]
        index += 1
    raise AssertionError(f"unclosed fn {name}")


class NotifierBindSeatTests(unittest.TestCase):
    def setUp(self) -> None:
        self.module_raw = _read("kernel-wddm/src/dxgk/notifier_bind.rs")
        self.module = _normalized(self.module_raw)
        self.vblank_raw = _read("kernel-wddm/src/vblank_chain.rs")
        self.vblank = _normalized(self.vblank_raw)
        self.dxgk = _normalized(_read_dxgk_logical())
        self.ampere = _normalized(
            _read("kernel-wddm/src/gsp_session/ampere.rs")
        )
        self.dispatch = _normalized(
            _read("kernel-wddm/src/gsp_session/ampere_s2_dispatch.rs")
        )
        self.session = _normalized(_read("kernel-wddm/src/gsp_session.rs"))

    def test_module_registered_and_functions_present(self) -> None:
        self.assertIn("pub(crate) mod notifier_bind;", self.dxgk)
        for name in (
            "bind_notifier_record",
            "unbind_notifier_record",
            "refresh_notifier_snapshot",
        ):
            self.assertIn(f"fn {name}(", self.module)
        for sig in (
            r"pub\(crate\) fn bind_notifier_record\(\s*state: &mut VblankChainState,"
            r"\s*lock: &SpinLock,\s*record_pa: u64,?\s*\) -> u64",
            r"pub\(crate\) fn unbind_notifier_record\(\s*state: &mut VblankChainState,"
            r"\s*lock: &SpinLock,\s*quiesced: bool,?\s*\) -> u64",
        ):
            self.assertRegex(self.module, sig)

    def test_map_and_unmap_tokens_live_only_outside_lock_slices(self) -> None:
        # Only the PASSIVE map/release helpers touch MmMapIoSpaceEx /
        # MmUnmapIoSpace, and neither helper takes state_lock.
        map_body = _fn_body(self.module, "map_record_page")
        unmap_body = _fn_body(self.module, "release_record_mapping")
        self.assertIn("MmMapIoSpaceEx(", map_body)
        self.assertNotIn("lock_raise_to_dpc", map_body)
        self.assertNotIn("state_lock", map_body)
        self.assertIn("MmUnmapIoSpace(", unmap_body)
        self.assertNotIn("lock_raise_to_dpc", unmap_body)
        self.assertNotIn("state_lock", unmap_body)
        # No lock-held slice in the seat contains a mapping call.
        for fn in self._functions():
            body = _fn_body(self.module, fn)
            if "lock_raise_to_dpc" in body:
                for tok in ("MmMapIoSpaceEx", "MmUnmapIoSpace", "map_record_page(", "release_record_mapping("):
                    self.assertNotIn(tok, body, f"{fn} lock-held slice has {tok}")
        self.assertEqual(self.module.count("MmMapIoSpaceEx("), 1)
        self.assertEqual(self.module.count("MmUnmapIoSpace("), 1)

    def test_bind_is_withdraw_first_then_validates_before_map(self) -> None:
        body = _fn_body(self.module, "bind_notifier_record")
        withdraw_at = body.index("withdraw_binding(state, lock)")
        release_at = body.index("release_record_mapping(old_va)")
        validate_at = body.index("record_pa_valid(record_pa)")
        map_at = body.index("map_record_page(record_pa)")
        publish_at = body.index("publish_binding(state, lock, record_pa, record_va)")
        # Withdraw-first: even a bad-PA rebind withdraws the old binding
        # first, so it can never stay published while the new PA refuses.
        self.assertLess(withdraw_at, release_at)
        self.assertLess(release_at, validate_at)
        self.assertLess(validate_at, map_at)
        self.assertLess(map_at, publish_at)
        self.assertNotIn("MmMapIoSpaceEx", body)
        self.assertNotIn("lock_raise_to_dpc", body)
        # Withdrawal is a locked note_notifier_binding(0) clear.
        withdraw = _fn_body(self.module, "withdraw_binding")
        self.assertIn("lock_raise_to_dpc", withdraw)
        self.assertIn("note_notifier_binding(state, 0)", withdraw)

    def test_publish_clears_binding_and_sample_before_publishing_mapped_va(self) -> None:
        # F-A3 clear-on-rebind: every (re)bind goes through the landed
        # note_notifier_binding setter (note_notifier_bound + readiness
        # note_bound clears valid/words) BEFORE the mapped VA is visible.
        publish = _fn_body(self.module, "publish_binding")
        clear_at = publish.index("note_notifier_binding(state, record_pa)")
        mapped_at = publish.index("note_notifier_mapped(state, record_va)")
        self.assertLess(
            clear_at,
            mapped_at,
            "binding/sample clear must precede mapped VA publication",
        )
        self.assertEqual(publish.count("note_notifier_binding("), 2)
        self.assertEqual(publish.count("note_notifier_mapped("), 1)
        # Landed setter: bind bridges chain generation into readiness
        # note_bound (which clears the sample on same-PA rebind too).
        setter = _fn_body(self.vblank, "note_notifier_binding")
        bound_at = setter.index("note_notifier_bound()")
        note_bound_at = setter.index("note_bound(NotifierClass::C67dCore, generation)")
        self.assertLess(bound_at, note_bound_at)
        self.assertEqual(setter.replace(" ", "").count("notifier_mapped_va=0"), 2)

    def test_unbind_clears_under_lock_before_any_unmap(self) -> None:
        body = _fn_body(self.module, "unbind_notifier_record")
        clear_at = body.index("withdraw_binding(state, lock)")
        unmap_at = body.index("release_record_mapping(old_va)")
        self.assertLess(clear_at, unmap_at, "unbind must clear BEFORE unmap")
        self.assertNotIn("MmUnmapIoSpace", body)
        self.assertNotIn("MmMapIoSpaceEx", body)
        self.assertLess(body.index("let old_va = withdraw_binding(state, lock)"), body.index("if !quiesced"))
        # No unmap token precedes the clear call anywhere in the file's
        # executable helper call sites (mutant: unmap-before-clear).
        self.assertNotIn("release_record_mapping(", _fn_body(self.module, "withdraw_binding"))

    def test_sampler_is_mapped_va_only_and_has_no_map_token(self) -> None:
        refresh = _fn_body(self.module, "refresh_notifier_snapshot")
        self.assertIn("sample_notifier_snapshot(state)", refresh)
        for forbidden in ("MmMapIoSpaceEx", "MmUnmapIoSpace", "map_record_page(", "release_record_mapping(", "write_volatile"):
            self.assertNotIn(forbidden, refresh, forbidden)
        sampler = _fn_body(self.vblank, "sample_notifier_snapshot")
        for forbidden in ("MmMapIoSpaceEx", "MmUnmapIoSpace", "map_record_page("):
            self.assertNotIn(forbidden, sampler, forbidden)
        self.assertIn("notifier_mapped_va != 0", sampler)
        self.assertIn("decode_notifier(NotifierClass::C67dCore, &words).is_ok()", sampler)

    def test_exactly_one_rearm_call_site_before_seat_push(self) -> None:
        sites = []
        registry = load_registry(ROOT)
        for path in sorted(KERNEL_SRC.rglob("*.rs")):
            rel = path.relative_to(ROOT).as_posix()
            if is_r2_portion(registry, rel):
                continue
            normalized = _normalized(read_text_for(registry, ROOT, path, encoding="utf-8"))
            count = normalized.count("note_notifier_rearmed(")
            if count:
                sites.append((rel, count))
        self.assertEqual(
            [s for s in sites if s[0] != "kernel-wddm/src/vblank_chain.rs"],
            [],
            "re-arm must live only in vblank_chain.rs",
        )
        self.assertEqual(sites, [("kernel-wddm/src/vblank_chain.rs", 1)])
        wrappers = _fn_body(self.vblank, "program_and_ack_head")
        rearm_at = wrappers.index("state.chain.note_notifier_rearmed()")
        seat_at = wrappers.index("call_program_seat(")
        ok_at = wrappers.index("if verdict == crate::flip_program::SEAT_OK")
        sample_at = wrappers.index("sample_notifier_snapshot(state)")
        ack_at = wrappers.index("note_program_accepted(cur.0)")
        # Plan s11.4 / G5-7 Ruling 1 order: re-arm -> push -> sample -> ack.
        self.assertLess(rearm_at, seat_at)
        self.assertLess(seat_at, ok_at)
        self.assertLess(ok_at, sample_at)
        self.assertLess(sample_at, ack_at)
        self.assertEqual(wrappers.count("state.chain.note_notifier_rearmed()"), 1)
        # Non-enabling: the C4 seat never returns SEAT_OK today.
        self.assertNotIn("return SEAT_OK", self.module)

    def test_slot_coordinates_sourcing_and_f4b_order(self) -> None:
        # Executor sources coordinates from the executor-stored slot
        # fields (never request echo) and calls the bind/refresh/ready
        # helper after steps 2-3 (and registration step 5).
        body = _fn_body(self.ampere, "ampere_s2_register_scanout")
        step3 = body.index("ampere_s2_step3_ctxdma_bind(cap, request)")
        step5 = body.index("ampere_s2_step5_register(state, request)")
        bind = body.index("bind_notifier_for_registration(")
        bind_call = body[bind : bind + 180]
        self.assertIn("state, lock, core_sync, core_record", bind_call)
        self.assertLess(step3, step5)
        self.assertLess(step5, bind)
        self.assertIn("slot.core_sync, slot.core_record", body)
        self.assertNotIn("request.phys_base", body[body.index("if code == 0"):])
        self.assertNotIn("request.backing_va", body[body.index("if code == 0"):])
        # Slot fields exist and are sourced from the verified handle map
        # (`core_sync` / `core_record`) by the dedicated seam setter.
        self.assertIn("pub core_sync: Option<", self.session)
        self.assertIn("pub core_record: Option<u8>", self.session)
        setter = _fn_body(self.dispatch, "ampere_s2_bind_notifier_coords")
        self.assertIn("verify_gate5_handle_map(handle_map)", setter)
        self.assertIn("state.core_sync = Some(handle_map.core_sync)", setter)
        self.assertIn("state.core_record = Some(handle_map.core_record)", setter)
        # Resolver reads only the coordinates; no request/caller echo.
        resolver = _fn_body(self.module, "record_pa_from_coords")
        self.assertIn("core_sync.start", resolver)
        self.assertIn("u64::from(core_record)", resolver)
        self.assertIn("NotifierSlot::from_dma_range(core_sync, record_pa)", resolver)
        # F4b ordering: bind -> sampler refresh -> registration-ready.
        hook = _fn_body(self.module, "bind_notifier_for_registration")
        bind_at = hook.index("bind_notifier_record_from_coords(")
        refresh_at = hook.index("refresh_notifier_snapshot(state, lock)")
        ready_at = hook.index("note_registration_ready(state, true)")
        self.assertLess(bind_at, refresh_at)
        self.assertLess(refresh_at, ready_at)
        self.assertEqual(hook.count("note_registration_ready(state, true)"), 1)
        # Lock discipline: the map helper is called outside the lock; the
        # cached lock acquisition in the hook is after refresh only.
        self.assertLess(hook.index("refresh_notifier_snapshot"), hook.index("lock_raise_to_dpc"))

    def test_pending_release_take_precedes_unmap_and_stash_retains_va(self) -> None:
        # FLIP-4b: the PASSIVE release seat takes (zeroing) the pending
        # VA under the lock FIRST, then unmaps outside the lock; the
        # non-quiesced unbind arm stashes instead of dropping the VA.
        release = _fn_body(self.module, "release_pending_notifier_record")
        take_at = release.index("take_pending_release(state, lock)")
        unmap_at = release.index("release_record_mapping(pending_va)")
        self.assertLess(take_at, unmap_at, "take must precede unmap")
        self.assertNotIn("lock_raise_to_dpc", release)
        self.assertNotIn("MmUnmapIoSpace", release)
        take = _fn_body(self.module, "take_pending_release")
        self.assertIn("lock_raise_to_dpc", take)
        self.assertIn("take_notifier_pending_release(state)", take)
        for forbidden in ("MmUnmapIoSpace", "release_record_mapping("):
            self.assertNotIn(forbidden, take, forbidden)
        stash = _fn_body(self.module, "stash_pending_release")
        self.assertIn("lock_raise_to_dpc", stash)
        self.assertIn("note_notifier_pending_release(state, va)", stash)
        unbind = _fn_body(self.module, "unbind_notifier_record")
        self.assertLess(
            unbind.index("stash_pending_release(state, lock, old_va)"),
            unbind.index("return 1"),
            "non-quiesced unbind must retain the VA as pending-release",
        )
        # Kernel state: the clear captures the published VA and stashes
        # it (one-pending rule) before zeroing the published field.
        clear = _fn_body(self.vblank, "clear_readiness")
        capture_at = clear.index("let withdrawn_va = state.notifier_mapped_va")
        zero_at = clear.index("state.notifier_mapped_va = 0")
        stash_at = clear.index("note_notifier_pending_release(state, withdrawn_va)")
        self.assertLess(capture_at, zero_at)
        self.assertLess(zero_at, stash_at)
        note = _fn_body(self.vblank, "note_notifier_pending_release")
        self.assertIn("va != 0", note)
        self.assertIn("state.notifier_pending_release_va == 0", note)
        take_state = _fn_body(self.vblank, "take_notifier_pending_release")
        self.assertIn("state.notifier_pending_release_va = 0", take_state)

    def test_stop_remove_release_only_after_poller_join(self) -> None:
        # FLIP-4b wiring: Stop/Remove clear first, join the poller, and
        # only then take+unmap at PASSIVE outside the lock; Remove
        # releases before the context free (the pending VA lives in it).
        for fn_name in ("dxgk_ddi_stop_device", "dxgk_ddi_remove_device"):
            body = _fn_body(self.dxgk, fn_name)
            clear_at = body.index("vblank_chain::stop_vblank(")
            guard_at = body.index("if !poller_stopped")
            release_at = body.index("release_pending_notifier_record(")
            self.assertLess(clear_at, guard_at)
            self.assertLess(guard_at, release_at, f"{fn_name}: release after poller join")
            self.assertEqual(body.count("release_pending_notifier_record("), 1)
            self.assertNotIn("lock_raise_to_dpc", body[guard_at:release_at])
        remove = _fn_body(self.dxgk, "dxgk_ddi_remove_device")
        self.assertLess(
            remove.index("release_pending_notifier_record("),
            remove.index("ExFreePoolWithTag(miniport_device_context"),
            "Remove must unmap before freeing the context holding the VA",
        )

    def test_tdr_release_seats_run_at_passive_after_the_clear(self) -> None:
        # Reset/RestartFromTimeout are PASSIVE_LEVEL [D] (raw doc pin);
        # each clears under the lock first, then releases at PASSIVE.
        raw = _read_dxgk_logical()
        for fn_name, clear_tok in (
            ("dxgk_ddi_reset_from_timeout", "vblank_chain::tdr_reset("),
            ("dxgk_ddi_restart_from_timeout", "vblank_chain::restart_after_tdr("),
        ):
            head = raw.index(f"fn {fn_name}(")
            doc = raw[max(0, head - 600):head]
            self.assertIn("IRQL: PASSIVE_LEVEL", doc, fn_name)
            body = _fn_body(self.dxgk, fn_name)
            self.assertLess(
                body.index(clear_tok),
                body.index("release_pending_notifier_record("),
                f"{fn_name}: clear must precede the PASSIVE release",
            )
            self.assertEqual(body.count("release_pending_notifier_record("), 1)

    def test_no_release_or_unmap_in_isr_or_dpc(self) -> None:
        # SRC-2b: the DIRQL ISR only dismisses/notifies/queues the DPC;
        # the DPC sampler reads the published VA under the lock. Neither
        # path may take, unmap, or map a notifier page.
        bodies = [
            _fn_body(self.dxgk, "dxgk_ddi_interrupt_routine"),
            _fn_body(self.dxgk, "dxgk_ddi_dpc_routine"),
            _fn_body(self.vblank, "isr_claim_and_notify"),
            _fn_body(self.vblank, "drain_to_notify"),
        ]
        for body in bodies:
            for forbidden in (
                "release_pending_notifier_record(",
                "release_record_mapping(",
                "MmUnmapIoSpace",
                "MmMapIoSpaceEx",
                "take_notifier_pending_release(",
            ):
                self.assertNotIn(forbidden, body, forbidden)

    def test_every_stop_vblank_clear_runs_under_state_lock(self) -> None:
        # §298: clear_readiness mutates notifier_mapped_va / pending-
        # release under state_lock, so EVERY stop_vblank seat (Stop,
        # Remove, D3 power, surprise removal) must hold the lock across
        # the call — a lock acquisition directly precedes each site.
        sites = [m.start() for m in re.finditer(r"vblank_chain::stop_vblank\(", self.dxgk)]
        self.assertEqual(len(sites), 4, "Stop/Remove/D3/surprise seats")
        # Exact adjacency: the lock block's guard drop is immediately
        # followed by the clear (an earlier unrelated lock in the same
        # DDI does not satisfy the pin — M6 mutant evidence).
        locked = "lock_raise_to_dpc() }; crate::vblank_chain::stop_vblank("
        self.assertEqual(
            self.dxgk.count(locked),
            4,
            "every stop_vblank seat must hold state_lock across the clear (§298)",
        )

    def test_d3_drains_at_passive_and_d0_drains_before_init(self) -> None:
        # §298 leak: init_in_place zeroes the pending field, so D3
        # drains right after its clear and D0 drains BEFORE the fresh
        # init (idempotent; covers a stash deferred past D3).
        body = _fn_body(self.dxgk, "dxgk_ddi_set_power_state")
        d3_at = body.index("if device_power_state == 4")
        d0_at = body.index("else if device_power_state == 1")
        d3_slice = body[d3_at:d0_at]
        self.assertIn("release_pending_notifier_record(", d3_slice, "D3 must drain")
        self.assertLess(
            d3_slice.index("lock_raise_to_dpc"),
            d3_slice.index("vblank_chain::stop_vblank("),
        )
        self.assertLess(
            d3_slice.index("vblank_chain::stop_vblank("),
            d3_slice.index("release_pending_notifier_record("),
            "D3: clear under lock, then PASSIVE drain outside it",
        )
        d0_slice = body[d0_at:]
        self.assertLess(
            d0_slice.index("release_pending_notifier_record("),
            d0_slice.index("init_in_place("),
            "D0: drain BEFORE init_in_place zeroes the pending field",
        )

    def test_surprise_removal_defers_the_drain_to_remove_stop(self) -> None:
        # §298: surprise removal clears under the lock (software only,
        # permit=false) but must NOT unmap on the removed device; the
        # stash drains at the Remove/Stop (or D0) PASSIVE seat.
        body = _fn_body(self.dxgk, "dxgk_ddi_notify_surprise_removal")
        self.assertIn(
            "lock_raise_to_dpc() }; crate::vblank_chain::stop_vblank(",
            body,
            "surprise clear must hold state_lock across stop_vblank (§298)",
        )
        self.assertIn("vblank_chain::stop_vblank(&mut ctx.vblank_chain, &mut ctx.bar0_map, false)", body)
        self.assertNotIn(
            "release_pending_notifier_record(",
            body,
            "surprise removal leaves the drain to Remove/Stop",
        )

    def _functions(self) -> list[str]:
        return re.findall(r"fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(", self.module)


if __name__ == "__main__":
    unittest.main()
