//! RED/GREEN tests for the shared source-pin logical source resolver
//! (`[A]`/`[V]` host-only; no production source moves).

#[path = "support/source_pins.rs"]
mod source_pins;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn fixture_dir(name: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "nvdriver-pins-{}-{}-{}",
        std::process::id(),
        name,
        stamp
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("create fixture root");
    root
}

fn write_file(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(path, text).expect("write fixture file");
}

fn with_fixture(name: &str, run: impl FnOnce(&Path)) {
    let root = fixture_dir(name);
    run(&root);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn facade_plus_portion_resolves_needle_and_red_mutant_drops_it() {
    with_fixture("split", |root| {
        write_file(
            root,
            "src/facade.rs",
            "// facade\npub fn facade_only() {}\n",
        );
        write_file(
            root,
            "src/parts/body.rs",
            "pub const PINNED_NEEDLE: u32 = 7; // split portion\n",
        );
        write_file(
            root,
            "tools/source_pin_registry.tsv",
            "src/facade.rs\tsrc/facade.rs\tsrc/parts/body.rs\n",
        );
        let paths =
            source_pins::resolve_paths_in(root, "src/facade.rs").expect("resolve fixture paths");
        assert_eq!(paths.len(), 2);
        let source = source_pins::try_source_in(root, "src/facade.rs")
            .expect("resolve fixture logical source");
        assert!(source.contains("pub fn facade_only()"));
        assert!(source.contains("PINNED_NEEDLE: u32 = 7"));
        assert!(source.find("facade_only") < source.find("PINNED_NEEDLE"));

        // RED mutant: remove the unchanged needle from the portion.
        write_file(root, "src/parts/body.rs", "pub const OTHER: u32 = 7;\n");
        let mutant = source_pins::try_source_in(root, "src/facade.rs")
            .expect("resolve mutant logical source");
        assert!(!mutant.contains("PINNED_NEEDLE: u32 = 7"));
    });
}

#[test]
fn missing_or_malformed_registry_fails_closed() {
    with_fixture("missing", |root| {
        write_file(root, "src/facade.rs", "pub fn f() {}\n");
        write_file(
            root,
            "tools/source_pin_registry.tsv",
            "src/facade.rs\tsrc/facade.rs\tsrc/parts/missing.rs\n",
        );
        assert!(source_pins::try_source_in(root, "src/facade.rs").is_err());
        assert!(source_pins::try_source_in(root, "../escape.rs").is_err());
        write_file(
            root,
            "tools/source_pin_registry.tsv",
            "src/a.rs\tsrc/a.rs\nsrc/a.rs\tsrc/b.rs\n",
        );
        assert!(source_pins::try_source_in(root, "src/a.rs").is_err());
    });
}

#[test]
fn real_registry_resolves_existing_pin_source() {
    let source = source_pins::source("kernel-wddm/src/gsp_session.rs");
    assert!(source.contains("pub struct GspRuntimeSession"));
    assert_eq!(
        source,
        source_pins::try_source("kernel-wddm/src/gsp_session.rs").expect("real registry source")
    );
    let paths =
        source_pins::resolve_paths_in(&source_pins::repo_root(), "src/nvidia/src/rmapi/mod.rs")
            .expect("real registry paths");
    assert_eq!(paths.len(), 13);
}
