"""Host-side VM run tooling (read-only evidence collection and decoding).

This package is created by the G5-8 escalation runbook ticket. The
read-only hang collector lives on the unmerged ``wt/vmproto`` branch
(``collect_hang_evidence.py`` / ``wait_and_collect``); this tree adds
only the offline gate-escalation decoder, ``gate_escalation.py``, so
the two can merge without file collisions.
"""
