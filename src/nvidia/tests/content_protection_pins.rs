//! Cross-layer content-protection pins (docs/CONTENT_PROTECTION_SPEC.md
//! Steps 1-KMDDOD, 4, 6). Host-only source/buffer checks; no KMD execution,
//! no VM, no GPU. Evidence `[A]` static + `[V]` host test.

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

/// Step 1 (KMDDOD half): the display-only caps writer delegates to the
/// shared core buffer writer that `rmapi::tests::kmdod_driver_caps_zero_region_pin_c2_step1`
/// pins, and performs no direct protection-field writes itself.
#[test]
fn kmdod_caps_writer_delegates_to_zero_pinned_core_helper() {
    let src = include_str!("../../../kernel-wddm/src/dxgk/kmdod.rs");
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

/// Step 6 (rule H1/H2 naming guard): `hdcp.rs` is named/documented as an
/// offline state-machine oracle only, it never feeds OPM/ELD answers, no
/// KMD source calls it or reads `keys_decrypted`, and no code source invents
/// a standalone Query/Enable HDCP DDI (only OPM query-interface exists).
#[test]
fn hdcp_model_naming_guard_never_feeds_opm_or_eld_and_has_no_kmd_callers() {
    let hdcp = include_str!("../src/gpu/display/hdcp.rs");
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

    let root = Path::new(REPO_ROOT);
    // No code source may name a nonexistent standalone HDCP DDI.
    let mut code_sources = source_files(&root.join("kernel-wddm/src"));
    code_sources.extend(source_files(&root.join("src/nvidia/src")));
    for (path, text) in &code_sources {
        for forbidden in [
            "DxgkDdiQueryHdcp",
            "DxgkDdiEnableHdcp",
            "QueryHdcp",
            "EnableHdcp",
        ] {
            assert!(
                !text.contains(forbidden),
                "{path} names nonexistent standalone HDCP DDI {forbidden}; use OPM terms"
            );
        }
    }

    // Rule H1/H2: the KMD is not allowed to call the oracle or read its key
    // flag as OPM/ELD evidence. Keep zero KMD callers.
    for (path, text) in &source_files(&root.join("kernel-wddm/src")) {
        for forbidden in [
            "authenticate_head",
            "load_decrypted_keys",
            "keys_decrypted",
            "HdcpController",
            "HdcpHeadSession",
            "HdcpVersion",
        ] {
            assert!(
                !text.contains(forbidden),
                "{path} must not reference HDCP oracle symbol {forbidden} (rule H1/H2)"
            );
        }
    }
}
