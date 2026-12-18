//! `docs/POWER_AER_MULTIGPU_SPEC.md` P5 source pins (`[V]` host-only).
//!
//! Pins that the read-only ASPM/AER decoder module has no write/unsafe/DDI
//! path, the KMD tree has no `PCI_EXPRESS_LINK_CONTROL` path, and `pci.rs`
//! selects only FLR reset bits (`[1<<5, 1<<0]`), never secondary-bus reset.

#[path = "support/source_pins.rs"]
mod source_pins;

use std::fs;
use std::path::{Path, PathBuf};

fn decoder_module_rs() -> &'static str {
    source_pins::source("src/nvidia/src/gpu/pcie_aspm_aer.rs")
}
fn aspm_decoder_rs() -> &'static str {
    source_pins::source("src/nvidia/src/gpu/pcie_aspm_aer/aspm.rs")
}
fn aer_decoder_rs() -> &'static str {
    source_pins::source("src/nvidia/src/gpu/pcie_aspm_aer/aer.rs")
}
fn pci_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/pci.rs")
}

fn squash(src: &str) -> String {
    let mut out = String::new();
    for line in src.lines() {
        let code = line.split("//").next().unwrap_or("");
        for ch in code.chars() {
            if !ch.is_whitespace() {
                out.push(ch);
            }
        }
    }
    out
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()));
    for entry in entries {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

#[test]
fn p5_decoder_module_has_no_write_path_and_kmd_has_no_aspm_writes() {
    for source in [decoder_module_rs(), aspm_decoder_rs(), aer_decoder_rs()] {
        let code = squash(source);
        for forbidden in [
            "unsafe",
            "write32",
            "write_volatile",
            "write_bytes",
            "write_unaligned",
            ".write(",
            "MmioAccess",
            "DxgkDdi",
        ] {
            assert!(
                !code.contains(forbidden),
                "read-only decoder module must not contain {forbidden:?}"
            );
        }
    }

    // Current KMD carries zero Link Control / ASPM write paths.
    let kmd_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kernel-wddm/src");
    let mut files = Vec::new();
    collect_rs_files(&kmd_root, &mut files);
    assert!(!files.is_empty(), "kernel-wddm source tree not found");
    for path in files {
        let text = fs::read_to_string(&path).expect("read kernel source");
        assert!(
            !text.contains("PCI_EXPRESS_LINK_CONTROL"),
            "{} contains a Link Control path",
            path.display()
        );
    }
}

#[test]
fn p5_pci_reset_selection_is_flr_only_no_secondary_bus_reset() {
    let pci = squash(pci_rs());
    let want = "ifbst>=0&&count>=1{letmutchosen:Option<(usize,u64)>=None;letpriorities:[u64;2]=[1<<5,1<<0];for&bitin&priorities{foridxin0..(countasusize).min(2){if(infos[idx].reset_type_supported&bit)!=0{chosen=Some((idx,bit));break;}}ifchosen.is_some(){break;}}ifletSome((idx,bit))=chosen{";
    assert_eq!(
        pci.matches(want).count(),
        1,
        "FLR-only priority selection block changed"
    );
    assert!(
        !pci.contains("1<<6"),
        "secondary-bus-reset bit 6 must stay unselected"
    );
    assert!(
        !pci.contains("1<<2"),
        "secondary-bus-reset bit 2 must stay unselected"
    );
    assert!(pci_rs().contains("Secondary-bus reset is deliberately NOT selected (D18)"));
}
