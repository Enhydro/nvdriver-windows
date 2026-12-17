#!/usr/bin/env python3
"""Windows-target stack-frame guard for kernel-wddm (Linux-runnable).

The authoritative frame check is the Windows PE gate
(tools/check_kernel_module.py on the linked .sys, step 7/7 of
validate_all.ps1), which cannot run without pwsh/WDK. This guard
closes the Linux-side gap: it cross-emits release assembly for
x86_64-pc-windows-msvc (same profile as build_sys.ps1: opt-level 2,
LTO, codegen-units 1 via the crate profile; target-feature flags
mirrored) and parses per-function `sub rsp` frame sizes from the
asm. No linker is needed: --emit=asm completes before the (absent)
link.exe step, and the .s output is still produced.

Attribution note: the PE checker attributes frames by the nearest
export symbol in the linked binary (DriverEntry), because internal
symbols are stripped; this guard attributes per asm label, which is
the stricter, more useful view. Limit: FAIL over 1024 bytes (the PE
limit), WARN over 768 bytes.

Usage:
  python3 tools/check_driverentry_frames.py            # compile + parse
  python3 tools/check_driverentry_frames.py --asm FILE.s  # parse only
Exit code 0 = all frames within limit, 1 = violation or tooling error.
"""

import argparse
import os
import re
import subprocess
import sys

LIMIT = 1024
WARN = 768
LABEL_RE = re.compile(r"^([A-Za-z_.$][\w.$]*):")
SUB_RE = re.compile(r"subq\s+\$(\d+),\s*%rsp")


def parse_frames(lines):
    """Return {function_label: max_frame_bytes} from asm lines."""
    frames = {}
    cur = None
    for line in lines:
        m = LABEL_RE.match(line)
        if m and not line.startswith(".L"):
            cur = m.group(1)
            frames.setdefault(cur, 0)
            continue
        if cur is not None:
            sm = SUB_RE.search(line)
            if sm:
                frames[cur] = max(frames[cur], int(sm.group(1)))
    return frames


def find_asm(out_root):
    candidates = []
    for dirpath, _dirs, files in os.walk(out_root):
        for f in files:
            if f.endswith(".s"):
                candidates.append(os.path.join(dirpath, f))
    if not candidates:
        return None
    return max(candidates, key=os.path.getmtime)


def emit_asm(repo_root):
    """Cross-emit release asm; returns the .s path or None.

    The windows-msvc link step fails without link.exe on Linux, but
    --emit=asm runs before linking and still writes the .s files.
    """
    env = dict(os.environ)
    env["RUSTFLAGS"] = "-C target-feature=-avx,-avx2,-fma"
    cmd = [
        "cargo", "rustc", "--release",
        "--target", "x86_64-pc-windows-msvc",
        "--manifest-path", os.path.join(repo_root, "kernel-wddm", "Cargo.toml"),
        "--lib", "--no-default-features", "--", "--emit=asm",
    ]
    proc = subprocess.run(cmd, env=env, capture_output=True, text=True)
    out_root = os.path.join(repo_root, "kernel-wddm", "target")
    path = find_asm(out_root)
    if path is None:
        sys.stderr.write(proc.stdout[-2000:] + proc.stderr[-2000:])
    return path


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--asm", help="parse an existing .s file instead of compiling")
    ap.add_argument("--root", default=None, help="repo root (default: script's parent)")
    args = ap.parse_args()
    repo_root = args.root or os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    path = args.asm or emit_asm(repo_root)
    if not path or not os.path.exists(path):
        print("FAIL: no asm emitted (is x86_64-pc-windows-msvc installed?)")
        return 1
    with open(path, errors="replace") as fh:
        frames = parse_frames(fh.readlines())
    if not frames:
        print(f"FAIL: no functions parsed from {path}")
        return 1
    over = sorted(((v, k) for k, v in frames.items() if v > LIMIT), reverse=True)
    warn = sorted(((v, k) for k, v in frames.items() if WARN < v <= LIMIT), reverse=True)
    for v, k in warn:
        print(f"WARN frame {v} > {WARN}: {k}")
    for v, k in over:
        print(f"FAIL frame {v} > {LIMIT}: {k}")
    print(f"checked {len(frames)} functions, max={max(frames.values())}, "
          f"over_limit={len(over)} over_warn={len(warn)} asm={path}")
    return 1 if over else 0


if __name__ == "__main__":
    sys.exit(main())
