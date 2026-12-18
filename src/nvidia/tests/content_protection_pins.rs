//! Cross-layer content-protection pins (docs/CONTENT_PROTECTION_SPEC.md
//! Steps 1-KMDDOD, 4, 6). Host-only source/buffer checks; no KMD execution,
//! no VM, no GPU. Evidence `[A]` static + `[V]` host test.

#[path = "support/source_pins.rs"]
mod source_pins;

use std::path::{Path, PathBuf};

const REPO_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

fn collect_rs(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(dir).expect("source directory readable");
    for entry in entries {
        let entry = entry.expect("directory entry");
        let path = entry.path();
        if path.is_dir() {
            collect_rs(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn source_files(root: &Path) -> Vec<(String, String)> {
    let mut paths = Vec::new();
    collect_rs(root, &mut paths);
    paths.sort();
    paths
        .into_iter()
        .map(|p| {
            let text = std::fs::read_to_string(&p).expect("Rust source readable");
            (p.display().to_string(), text)
        })
        .collect()
}

fn assert_sources_lack(dir: &Path, forbidden: &[&str], reason: &str) {
    for (path, text) in source_files(dir) {
        for token in forbidden {
            assert!(
                !text.contains(token),
                "{path} must not contain {token} ({reason})"
            );
        }
    }
}

/// Step 1 (KMDDOD half): the display-only caps writer delegates to the
/// shared core buffer writer that
/// `rmapi::tests::kmdod_driver_caps_zero_region_pin_c2_step1` pins, and
/// performs no direct protection-field writes itself.
#[test]
fn kmdod_caps_writer_delegates_to_zero_pinned_core_helper() {
    let src = source_pins::source("kernel-wddm/src/dxgk/kmdod.rs");
    let start = src
        .find("unsafe extern \"system\" fn kmdod_query_adapter_info")
        .expect("KMDDOD QueryAdapterInfo handler");
    let rest = &src[start..];
    let end = rest.find("\n}\n").unwrap_or(rest.len());
    let body = &rest[..end];
    assert!(
        body.contains("nv_win_core::rmapi::fill_kmdod_driver_caps(out)"),
        "KMDDOD caps writer must use the host-pinned core writer"
    );
    assert!(
        !body.contains("out["),
        "KMDDOD handler must not write caps fields directly outside the pinned helper"
    );
    for forbidden in ["OPM", "HDCP", "hdcp", "ContentProtection", "CopyProtection"] {
        assert!(
            !body.contains(forbidden),
            "KMDDOD caps handler must not mention/claim protection surface: {forbidden}"
        );
    }
}

/// Step 6 (rule H1/H2 naming guard): `hdcp.rs` is documented as an
/// offline state-machine oracle only that never feeds OPM/ELD answers.
#[test]
fn hdcp_model_docs_name_state_machine_oracle_only() {
    let hdcp = source_pins::source("src/nvidia/src/gpu/display/hdcp.rs");
    for needle in [
        "offline",
        "state-machine oracle",
        "Rule H1",
        "Rule H2",
        "OPM",
        "ELD",
        "never feed",
        "no key material",
        "no standalone",
    ] {
        assert!(
            hdcp.contains(needle),
            "hdcp.rs naming/doc guard missing {needle:?}"
        );
    }
}

/// Step 6: no code source may name a nonexistent standalone Query/Enable
/// HDCP DDI (only the documented OPM query-interface surface exists).
#[test]
fn code_never_names_standalone_hdcp_ddi() {
    let root = Path::new(REPO_ROOT);
    let forbidden = [
        "DxgkDdiQueryHdcp",
        "DxgkDdiEnableHdcp",
        "QueryHdcp",
        "EnableHdcp",
    ];
    assert_sources_lack(
        &root.join("kernel-wddm/src"),
        &forbidden,
        "standalone HDCP DDI does not exist; use OPM terms",
    );
    assert_sources_lack(
        &root.join("src/nvidia/src"),
        &forbidden,
        "standalone HDCP DDI does not exist; use OPM terms",
    );
}

/// Step 6 rules H1/H2: the KMD is not allowed to call the HDCP oracle or
/// read its key flag as OPM/ELD evidence; keep zero KMD callers.
#[test]
fn kmd_never_calls_hdcp_oracle_or_reads_key_flag() {
    let root = Path::new(REPO_ROOT);
    let forbidden = [
        "authenticate_head",
        "load_decrypted_keys",
        "keys_decrypted",
        "HdcpController",
        "HdcpHeadSession",
        "HdcpVersion",
    ];
    assert_sources_lack(
        &root.join("kernel-wddm/src"),
        &forbidden,
        "rule H1/H2: HDCP oracle never feeds KMD OPM/ELD answers",
    );
}
