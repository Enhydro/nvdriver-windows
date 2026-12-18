use super::inventory::DriverPackageRecord;

pub(super) struct PendingPackage {
    published_name: String,
    provider: Option<String>,
    driver_version: Option<String>,
    signer: Option<String>,
    date: Option<String>,
}

impl PendingPackage {
    pub(super) fn new(published_name: &str) -> Self {
        Self {
            published_name: published_name.to_owned(),
            provider: None,
            driver_version: None,
            signer: None,
            date: None,
        }
    }

    pub(super) fn finish(self) -> Result<DriverPackageRecord, String> {
        if self.published_name.trim().is_empty() {
            return Err("pnputil entry has an empty Published Name".to_owned());
        }
        let provider = self
            .provider
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                format!(
                    "pnputil entry {} is missing Provider Name",
                    self.published_name
                )
            })?;
        let driver_version = self
            .driver_version
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| {
                format!(
                    "pnputil entry {} is missing Driver Version",
                    self.published_name
                )
            })?;
        Ok(DriverPackageRecord {
            published_name: self.published_name,
            provider,
            driver_version,
            signer: self.signer.filter(|value| !value.trim().is_empty()),
            is_loaded: false,
            is_staged: true,
            rank: None,
            date: self.date,
            rollback_backup_designated: false,
        })
    }
}

pub(super) fn split_version_and_date(raw: &str) -> (String, Option<String>) {
    let mut parts = raw.split_whitespace();
    let first = parts.next().unwrap_or_default();
    let rest = parts.collect::<Vec<_>>().join(" ");
    if !rest.is_empty()
        && (first.contains('/') || first.contains('-'))
        && first.chars().any(|ch| ch.is_ascii_digit())
    {
        (rest, Some(first.to_owned()))
    } else {
        (raw.trim().to_owned(), None)
    }
}

/// Fixture-tested fallback parser for `pnputil /enum-drivers` text.
///
/// PnPUtil output is a human interface, not a stable API, and does not
/// report loaded state, rank, or rollback designation; parsed records are
/// marked staged with those fields unknown. Malformed entries fail closed.
pub fn parse_pnputil_enum_drivers(text: &str) -> Result<Vec<DriverPackageRecord>, String> {
    let mut records = Vec::new();
    let mut current: Option<PendingPackage> = None;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            if let Some(pending) = current.take() {
                records.push(pending.finish()?);
            }
            continue;
        }
        if line.eq_ignore_ascii_case("Microsoft PnP Utility") {
            continue;
        }
        let Some((key, value)) = line.split_once(':') else {
            return Err(format!("malformed pnputil line {line:?}"));
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim();
        match key.as_str() {
            "published name" => {
                if let Some(pending) = current.take() {
                    records.push(pending.finish()?);
                }
                current = Some(PendingPackage::new(value));
            }
            "provider name" => {
                if let Some(pending) = current.as_mut() {
                    pending.provider = Some(value.to_owned());
                }
            }
            "driver version" => {
                if let Some(pending) = current.as_mut() {
                    let (version, date) = split_version_and_date(value);
                    pending.driver_version = Some(version);
                    pending.date = date;
                }
            }
            "signer name" => {
                if let Some(pending) = current.as_mut() {
                    pending.signer = Some(value.to_owned());
                }
            }
            _ => {}
        }
    }
    if let Some(pending) = current.take() {
        records.push(pending.finish()?);
    }
    if records.is_empty() {
        return Err("no Published Name entries found in pnputil /enum-drivers text".to_owned());
    }
    records.sort_by(|left, right| left.published_name.cmp(&right.published_name));
    for window in records.windows(2) {
        if window[0].published_name == window[1].published_name {
            return Err(format!(
                "duplicate Published Name {} in pnputil text",
                window[0].published_name
            ));
        }
    }
    Ok(records)
}
