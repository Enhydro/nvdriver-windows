//! WI-10 MST audit pins: pinning-table completeness + kernel sideband guard.
//!
//! `[A]` static source/doc checks only. No wire bytes, no VM/GPU claim.

#[path = "support/source_pins.rs"]
mod source_pins;

use std::path::Path;

fn model_rs() -> &'static str {
    source_pins::source("src/nvidia/src/gpu/display/mst_topology_model.rs")
}
fn doc_md() -> &'static str {
    source_pins::source("docs/MST_TOPOLOGY_MODEL.md")
}
const KERNEL_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../kernel-wddm/src");

fn table_first_columns() -> Vec<String> {
    let mut out = Vec::new();
    for line in doc_md().lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("| `") {
            continue;
        }
        let mut cells = trimmed.split('|');
        let _ = cells.next();
        if let Some(first) = cells.next() {
            out.push(first.trim().trim_matches('`').to_string());
        }
    }
    out
}

fn count_item(items: &[String], name: &str) -> usize {
    items.iter().filter(|s| s.as_str() == name).count()
}

#[test]
fn wi10_pinning_table_covers_every_model_const_and_request_exactly_once() {
    let items = table_first_columns();
    assert!(!items.is_empty(), "pinning table must have rows");
    // Every `pub const NAME` in the model appears exactly once in the table.
    let mut checked = 0usize;
    for line in model_rs().lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("pub const ") {
            if rest.starts_with("fn ") {
                continue;
            }
            if let Some(name) = rest.split(':').next() {
                let name = name.trim();
                assert!(
                    count_item(&items, name) == 1,
                    "pub const {name} must appear exactly once in the MST pinning table"
                );
                checked += 1;
            }
        }
    }
    assert!(checked >= 7, "expected the seven model pub consts");
    // Every SbRequest variant appears exactly once.
    for variant in [
        "LinkAddress",
        "EnumPathResources",
        "AllocatePayload",
        "QueryPayload",
        "ClearPayloadTable",
        "ConnStatusNotify",
        "RemoteDpcdRead",
        "RemoteDpcdWrite",
        "PowerUpPhy",
        "PowerDownPhy",
    ] {
        let name = format!("SbRequest::{variant}");
        assert!(
            count_item(&items, &name) == 1,
            "{name} must appear exactly once in the pinning table"
        );
    }
    // Every table verdict row is one of the allowed audit verdicts; no
    // SPEC-DERIVED-CITED claim exists without a pinned public section.
    let mut rows = 0usize;
    for line in doc_md().lines() {
        let t = line.trim();
        if t.starts_with("| `") {
            rows += 1;
            assert!(
                t.contains("UNVERIFIED-RETAIN-CORE-ONLY"),
                "row must be UNVERIFIED-RETAIN-CORE-ONLY: {t}"
            );
        }
    }
    assert_eq!(rows, items.len());
}

#[test]
fn wi10_kernel_has_zero_mst_sideband_transactions_and_log_only_rad() {
    // No hardware-ready/attach verdict path exists in the model code pre-G5.
    let code_only: String = model_rs()
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!code_only.contains("hardware_ready"));
    assert!(!code_only.contains("hardware-ready"));
    // Only the three log-only direct-stream symbols may be referenced from
    // kernel code; any sideband/route/VCPI symbol is a guard violation.
    let allowed = ["Rad", "encode_rad", "crc4_itu"];
    let mut files = 0usize;
    let mut refs = 0usize;
    let mut stack = vec![Path::new(KERNEL_ROOT).to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).expect("kernel src readable") {
            let p = entry.expect("dir entry").path();
            if p.is_dir() {
                stack.push(p);
                continue;
            }
            if p.extension().and_then(|e| e.to_str()) != Some("rs") {
                continue;
            }
            files += 1;
            let text = std::fs::read_to_string(&p).expect("kernel rs readable");
            let mut rest = text.as_str();
            while let Some(pos) = rest.find("mst_topology_model::") {
                let after = &rest[pos + "mst_topology_model::".len()..];
                let sym: String = after
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                assert!(
                    allowed.contains(&sym.as_str()),
                    "{} references forbidden MST symbol mst_topology_model::{sym}",
                    p.display()
                );
                refs += 1;
                rest = &after[sym.len()..];
            }
            // Generic sideband-load-bearing type names must never enter KMD.
            for needle in [
                "VcpiTable",
                "plan_routes",
                "release_endpoint",
                "encode_sb_port",
                "encode_path_resources",
                "encode_allocate_payload",
                "encode_conn_status",
                "ConnStatusNotify",
                "AllocatePayloadReq",
            ] {
                assert!(
                    !text.contains(needle),
                    "{} contains forbidden MST sideband symbol {needle}",
                    p.display()
                );
            }
        }
    }
    assert!(files > 10);
    assert!(refs >= 3, "expected the pinned log-only RAD references");
    // The existing log-only direct-stream RAD decision stays in
    // QueryChildRelations with no wire/sideband call.
    let dxgk = source_pins::source("kernel-wddm/src/dxgk.rs");
    let start = dxgk
        .find("fn dxgk_ddi_query_child_relations(")
        .expect("relations handler");
    let rest = &dxgk[start..];
    let end = ["\nunsafe extern", "\npub(in crate::dxgk) unsafe extern"]
        .iter()
        .filter_map(|needle| rest.find(needle))
        .min()
        .unwrap_or(rest.len());
    let body = &rest[..end];
    assert!(body.contains("Rad::direct()"));
    assert!(body.contains("encode_rad("));
    assert!(body.contains("crc4_itu("));
    assert!(body.contains("b\"KdMstLp\""));
    assert!(!body.contains("pack_message"));
    assert!(!body.contains("VcpiTable"));
    assert!(!body.contains("bar0"));
}
