//! Shared source-pin resolver for host tests (`[A]`/`[V]` offline only).
//!
//! Reads `tools/source_pin_registry.tsv` and returns the **logical source** for
//! a pinned path: the facade file followed by its ordered split portions (see
//! `docs/SOURCE_PIN_REGISTRY.md`). Integration tests may declare this module:
//!
//! ```ignore
//! #[path = "support/source_pins.rs"]
//! mod source_pins;
//! ```
//!
//! and replace a compile-time single-file pin
//! `const X: &str = include_str!("...");` with either a function
//! `fn x() -> &'static str { source_pins::source("repo/relative/path.rs") }`
//! (calling sites use `x()`) or a local `let x = source_pins::source(...);`.
//! Needles/assertions stay unchanged.
//!
//! API:
//! - `source(logical_path) -> &'static str` — cached; panics with a clear
//!   message if the registry or a source file is missing/malformed.
//! - `try_source(logical_path) -> Result<String, String>` — uncached real tree.
//! - `try_source_in(root, logical_path) -> Result<String, String>` — fixture
//!   root (used by registry tests and by host tooling).
//! - `resolve_paths_in(root, logical_path) -> Result<Vec<PathBuf>, String>`.
//! - `repo_root() -> PathBuf` — walks up from `CARGO_MANIFEST_DIR` to the
//!   directory containing `tools/source_pin_registry.tsv`.
//!
//! Boundary rule: facade and portions are concatenated in registry order with
//! one `\n` inserted only when the previous part does not already end in one.

#![allow(dead_code)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const REGISTRY_REL: &str = "tools/source_pin_registry.tsv";

#[derive(Clone, Debug)]
struct Entry {
    facade: String,
    portions: Vec<String>,
}

fn normalize_rel(raw: &str) -> Result<String, String> {
    let text = raw.trim().replace('\\', "/");
    let text = text.trim_start_matches("./");
    if text.is_empty() || text.starts_with('/') || text.starts_with("../") {
        return Err(format!("registry path must be repo-relative: {raw:?}"));
    }
    let parts: Vec<&str> = text.split('/').collect();
    if parts
        .iter()
        .any(|p| p.is_empty() || *p == "." || *p == "..")
    {
        return Err(format!(
            "registry path contains traversal/empty part: {raw:?}"
        ));
    }
    Ok(parts.join("/"))
}

fn parse_registry(text: &str) -> Result<HashMap<String, Entry>, String> {
    let mut entries: HashMap<String, Entry> = HashMap::new();
    let mut seen_paths: HashMap<String, String> = HashMap::new();
    for (idx, raw) in text.lines().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = raw.split('\t').collect();
        if fields.len() != 2 && fields.len() != 3 {
            return Err(format!(
                "line {line_no}: expected 2 or 3 tab-separated fields, got {}",
                fields.len()
            ));
        }
        let logical = normalize_rel(fields[0])?;
        let facade = normalize_rel(fields[1])?;
        let portions: Vec<String> = if fields.len() == 3 {
            fields[2]
                .split(',')
                .map(str::trim)
                .filter(|p| !p.is_empty())
                .map(normalize_rel)
                .collect::<Result<Vec<_>, _>>()?
        } else {
            Vec::new()
        };
        if entries.contains_key(&logical) {
            return Err(format!(
                "line {line_no}: duplicate logical source {logical:?}"
            ));
        }
        if portions.iter().any(|p| p == &facade) {
            return Err(format!("line {line_no}: facade listed as its own portion"));
        }
        let mut unique_portions = portions.clone();
        unique_portions.sort();
        unique_portions.dedup();
        if unique_portions.len() != portions.len() {
            return Err(format!("line {line_no}: duplicate portion path"));
        }
        for rel in std::iter::once(&logical)
            .chain(std::iter::once(&facade))
            .chain(portions.iter())
        {
            if let Some(owner) = seen_paths.get(rel) {
                if owner != &logical {
                    return Err(format!(
                        "line {line_no}: path {rel:?} already belongs to {owner:?}"
                    ));
                }
            }
            seen_paths.insert(rel.clone(), logical.clone());
        }
        entries.insert(logical, Entry { facade, portions });
    }
    Ok(entries)
}

fn load_registry(root: &Path) -> Result<HashMap<String, Entry>, String> {
    let path = root.join(REGISTRY_REL);
    let text = fs::read_to_string(&path)
        .map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    parse_registry(text.trim_start_matches('\u{feff}'))
}

fn entry_for<'a>(
    entries: &'a HashMap<String, Entry>,
    logical_or_path: &str,
) -> Result<Option<&'a Entry>, String> {
    let key = normalize_rel(logical_or_path)?;
    if let Some(entry) = entries.get(&key) {
        return Ok(Some(entry));
    }
    for entry in entries.values() {
        if entry.facade == key || entry.portions.iter().any(|p| p == &key) {
            return Ok(Some(entry));
        }
    }
    Ok(None)
}

fn paths_for_in(
    root: &Path,
    entries: &HashMap<String, Entry>,
    logical_or_path: &str,
) -> Result<Vec<PathBuf>, String> {
    let key = normalize_rel(logical_or_path)?;
    let paths: Vec<String> = match entry_for(entries, &key)? {
        Some(entry) => {
            let mut all = vec![entry.facade.clone()];
            all.extend(entry.portions.iter().cloned());
            all
        }
        None => vec![key],
    };
    let resolved: Vec<PathBuf> = paths.iter().map(|rel| root.join(rel)).collect();
    let missing: Vec<String> = resolved
        .iter()
        .filter(|p| !p.is_file())
        .map(|p| p.display().to_string())
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "source-pin logical source {logical_or_path:?} has missing file(s): {}",
            missing.join(", ")
        ));
    }
    Ok(resolved)
}

fn read_part(path: &Path) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}

fn join_parts(parts: &[String]) -> String {
    let mut out = String::new();
    for part in parts {
        if out.is_empty() {
            out.push_str(part);
            continue;
        }
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(part);
    }
    out
}

/// Resolve and concatenate a logical source relative to an explicit repo
/// `root` (used by fixtures and registry tests).
pub fn try_source_in(root: &Path, logical_or_path: &str) -> Result<String, String> {
    let entries = load_registry(root)?;
    let paths = paths_for_in(root, &entries, logical_or_path)?;
    let mut parts = Vec::with_capacity(paths.len());
    for path in paths {
        parts.push(read_part(&path)?);
    }
    Ok(join_parts(&parts))
}

/// Resolve facade + ordered portions for a logical source under `root`.
pub fn resolve_paths_in(root: &Path, logical_or_path: &str) -> Result<Vec<PathBuf>, String> {
    let entries = load_registry(root)?;
    paths_for_in(root, &entries, logical_or_path)
}

/// Locate the repository root from this test crate's manifest directory.
pub fn repo_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    for ancestor in manifest.ancestors() {
        if ancestor.join(REGISTRY_REL).is_file() {
            return ancestor.to_path_buf();
        }
    }
    panic!("cannot locate {REGISTRY_REL} above {}", manifest.display());
}

/// Uncached logical-source read from the real repository tree.
pub fn try_source(logical_or_path: &str) -> Result<String, String> {
    try_source_in(&repo_root(), logical_or_path)
}

fn cache() -> &'static Mutex<HashMap<String, &'static str>> {
    static CACHE: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Cached `&'static str` logical source for source-pin assertions.
pub fn source(logical_or_path: &str) -> &'static str {
    let mut guard = match cache().lock() {
        Ok(guard) => guard,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(&found) = guard.get(logical_or_path) {
        return found;
    }
    let text = match try_source(logical_or_path) {
        Ok(text) => text,
        Err(err) => panic!("source pin {logical_or_path:?} failed: {err}"),
    };
    let leaked: &'static str = Box::leak(text.into_boxed_str());
    guard.insert(logical_or_path.to_string(), leaked);
    leaked
}
