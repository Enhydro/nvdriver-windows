#!/usr/bin/env bash
# preflight_host_safety.sh — read-only host safety preflight wrapper.
#
# Thin pass-through to tools/host_safety_report.py: runs the previous-
# boot journal check, the opt-in hw-ok flag gate, the per-boot launch
# counter, and the sysfs AER/link/IOMMU/driver reads, then prints the
# PASS/FAIL scorecard. It never writes to sysfs, never binds/unbinds
# drivers, never resets PCI devices, never starts/stops VMs, and
# never reboots/shuts down/suspends anything. Its only write is the
# launch-counter JSON in $HOME (performed by the Python tool).
#
# usage: preflight_host_safety.sh [--acknowledge-crash] [--json] [--device BDF]...
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
exec python3 "$REPO/tools/host_safety_report.py" "$@"
