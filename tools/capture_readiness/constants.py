"""Static configuration and token tables for the capture-readiness audit.

Spec sources: ``docs/CONTENT_PROTECTION_SPEC.md`` (must-not-claim
rules), ``docs/ESCAPE_SECURITY_REVIEW.md`` (F1/F4 sites and contract
tests), and ``docs/FEATURE_ROADMAP.md`` Tier 4 / F6 (capture is gated on
Escape F1-F7, and no proprietary capture or injection surface is planned).
"""

from __future__ import annotations

import re

DEFAULT_BASELINE = "tools/capture_readiness_baseline.json"
DEFAULT_LIMITS = {
    "synthetic_vblank_allowlist_max": 1,
    "synthetic_event_baseline_max": 0,
}

SCAN_DIRS = ("src", "kernel-wddm", "umd", "apps", "packaging")
RUST_EXT = ".rs"
SCANNED_EXTENSIONS = (
    ".rs",
    ".h",
    ".c",
    ".cpp",
    ".inf",
    ".ps1",
    ".toml",
    ".cfg",
)
TEXT_COMMENT_PREFIX = {".inf": ";", ".ps1": "#"}
EXCLUDED_FILES = {"tools/audit_capture_readiness.py"}
EXCLUDED_DIR_PARTS = {".git", "target", "__pycache__"}
MAX_TEXT_CHARS = 140

# Matched against comment/string-stripped source, so `extern "system"` appears
# as `extern` followed by whitespace.
FN_RE = re.compile(
    r"(?m)^[ \t]*(?:pub(?:\s*\([^)]*\))?\s+)?(?:const\s+)?(?:unsafe\s+)?"
    r"(?:async\s+)?(?:extern\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)"
)

# Positive HDCP/OPM protection claims and OPM interface identifiers.
PROTECTION_TOKENS = (
    ("GUID_DEVINTERFACE_OPM", re.compile(r"\bGUID_DEVINTERFACE_OPM\b")),
    ("DXGK_OPM_INTERFACE", re.compile(r"\bDXGK_OPM_INTERFACE\b")),
    (
        "DxgkDdiOPM",
        re.compile(r"\b(?:DxgkDdi|dxgk_ddi)_?OPM[A-Za-z0-9_]*\b"),
    ),
    (
        "OPMGetCertificate",
        re.compile(
            r"\bOPM(?:GetCertificate|CreateProtectedOutput|ConfigureProtectedOutput"
            r"|GetInformation|DestroyProtectedOutput)\w*"
        ),
    ),
    ("DXGKMDT_OPM", re.compile(r"\bDXGKMDT_OPM_[A-Za-z0-9_]*\b")),
    ("OPM_HDCP_ON", re.compile(r"\b(?:DXGKMDT_)?OPM_HDCP_ON\b")),
    ("authenticated_true", re.compile(r"\bauthenticated\s*:\s*true\b")),
    ("encryption_enabled_true", re.compile(r"\bencryption_enabled\s*:\s*true\b")),
    ("support_hdcp_true", re.compile(r"\bsupport_hdcp\s*(?::\s*true|=\s*true)\b")),
)

# Capture APIs in driver code, proprietary capture SDK identifiers, and
# process/DLL injection APIs. None may appear in production source.
CAPTURE_INJECTION_TOKENS = (
    ("IDXGIOutputDuplication", re.compile(r"\bIDXGIOutputDuplication\b")),
    ("DuplicateOutput", re.compile(r"\bDuplicateOutput\b")),
    ("AcquireNextFrame", re.compile(r"\bAcquireNextFrame\b")),
    ("Direct3D11CaptureFramePool", re.compile(r"\bDirect3D11CaptureFramePool\b")),
    ("GraphicsCaptureSession", re.compile(r"\bGraphicsCaptureSession\b")),
    ("GraphicsCaptureItem", re.compile(r"\bGraphicsCaptureItem\b")),
    ("WindowsGraphicsCapture", re.compile(r"Windows\.Graphics\.Capture")),
    ("NvFBC", re.compile(r"\bNvFBC[A-Za-z0-9_]*\b|\bnvfbc[A-Za-z0-9_]*\b")),
    ("ShadowPlay", re.compile(r"\bShadowPlay\b")),
    ("GameStream", re.compile(r"\bGameStream\b")),
    (
        "NvEncSdk",
        re.compile(
            r"\bNvEnc(?:OpenEncodeSession|CreateEncoder|EncodePicture|LockBitstream"
            r"|UnlockBitstream|DestroyEncoder)\w*\b"
        ),
    ),
    ("SetWindowsHookEx", re.compile(r"\bSetWindowsHookEx[A-Za-z]*\b")),
    ("CreateRemoteThread", re.compile(r"\bCreateRemoteThread\b")),
    ("WriteProcessMemory", re.compile(r"\bWriteProcessMemory\b")),
    ("NtWriteVirtualMemory", re.compile(r"\b(?:Nt|Zw)WriteVirtualMemory\b")),
    ("NtSuspendProcess", re.compile(r"\b(?:Nt|Zw)(?:Suspend|Resume)Process\b")),
)

F1_RAW_COPY_RE = re.compile(r"\bcopy_nonoverlapping\s*\(")
F1_WRAPPING_ADD_RE = re.compile(r"\bwrapping_add\s*\(")
F4_UNCHECKED_ROUND_RE = re.compile(r"\+\s*0xfff\b")
IGNORE_F_RE = re.compile(r'#\[ignore\s*=\s*"F([0-9]+)"\s*\]')
ADMIN_PLAIN_CREATE_RE = re.compile(r"\bIoCreateDevice\s*\(")

# Escape F1/F4 inventory targets: (file, function names, family).
ESCAPE_TARGETS = (
    ("kernel-wddm/src/dxgk/escape.rs", ("dxgk_ddi_escape",), "f1"),
    (
        "kernel-wddm/src/dxgk.rs",
        ("dxgk_ddi_create_allocation", "dxgk_ddi_open_allocation"),
        "f4",
    ),
    ("src/nvidia/src/wddm_state.rs", ("create_allocation",), "f4"),
)

ESCAPE_TEST_FILES = (
    "src/common/abi/tests/escape_security.rs",
    "src/nvidia/tests/escape_security.rs",
    "kernel-wddm/src/dxgk/escape.rs",
)

# (finding kind, file, test function name) that must stay present.
EXPECTED_ESCAPE_TESTS = (
    (
        "escape_f1_test_missing",
        "src/common/abi/tests/escape_security.rs",
        "f1_pointer_list_parsers_reject_ceiling_crossing_ranges",
    ),
    (
        "escape_f2_test_missing",
        "src/nvidia/tests/escape_security.rs",
        "f2_mutating_and_unknown_controls_never_forward_flat",
    ),
    (
        "escape_f3_test_missing",
        "src/nvidia/tests/escape_security.rs",
        "f3_dispatch_control_params_rejects_zero_client",
    ),
    (
        "escape_f4_test_missing",
        "src/nvidia/tests/escape_security.rs",
        "f4_create_allocation_rejects_absurd_size",
    ),
    (
        "escape_f4_test_missing",
        "kernel-wddm/src/dxgk/escape.rs",
        "f4_kernel_alloc_round_must_not_overflow",
    ),
    (
        "escape_f5_test_missing",
        "kernel-wddm/src/dxgk/escape.rs",
        "f5_kernel_segment_desc_ptr_must_be_validated",
    ),
    (
        "escape_f6_test_missing",
        "src/nvidia/tests/escape_security.rs",
        "f6_query_adapter_fills_zero_the_output_buffer",
    ),
    (
        "escape_f7_test_missing",
        "kernel-wddm/src/dxgk/escape.rs",
        "f7_kernel_admin_create_must_require_privilege",
    ),
)

ADMIN_DEVICE_FILE = "kernel-wddm/src/admin.rs"
SYNTHETIC_BASELINE_FILE = "tools/synthetic_events_baseline.json"
ANALOG_COPY_FN = "dxgk_ddi_set_target_analog_copy_protection"
