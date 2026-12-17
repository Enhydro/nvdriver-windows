//! Shared evidence/source labels for every rendered CPL value.
//!
//! The Control Panel honesty contract requires each number to identify how
//! it was obtained: a live read-only backend query (`backend_query`), the
//! deterministic mock fixture (`mock`), a synthetic offline model
//! (`synthetic_offline_model`), or an explicit missing value (`unavailable`).
//! JSON `null` is never rendered as zero, and a missing value never inherits
//! a neighbouring sample's label.

/// Evidence/source labels used by the panel's honesty contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    BackendQuery,
    Mock,
    SyntheticOfflineModel,
    Unavailable,
}

impl Source {
    pub const fn label(self) -> &'static str {
        match self {
            Source::BackendQuery => "backend_query",
            Source::Mock => "mock",
            Source::SyntheticOfflineModel => "synthetic_offline_model",
            Source::Unavailable => "unavailable",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "backend_query" => Ok(Source::BackendQuery),
            "mock" => Ok(Source::Mock),
            "synthetic_offline_model" => Ok(Source::SyntheticOfflineModel),
            "unavailable" => Ok(Source::Unavailable),
            other => Err(format!("unknown source label {other:?}")),
        }
    }
}

#[cfg(test)]
#[path = "source_tests.rs"]
mod tests;
