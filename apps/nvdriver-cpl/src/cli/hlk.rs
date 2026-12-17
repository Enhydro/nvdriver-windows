pub(super) fn parse_yes_no(raw: &str, flag: &str) -> Result<bool, String> {
    match raw {
        "yes" => Ok(true),
        "no" => Ok(false),
        other => Err(format!("{flag} expects yes|no, got {other:?}")),
    }
}

pub(super) fn hlk_command(args: &[String], json: bool) -> Result<String, String> {
    const USAGE: &str = "usage: hlk preflight [--inf-hygiene TEXT] [--pe-gate TEXT] [--driver-ver-stamped yes|no] [--catalog-present yes|no] [--signature-status TEXT] [--playlist TEXT] [--json]";
    if args.first().map(String::as_str) != Some("preflight") {
        return Err(USAGE.to_owned());
    }
    let mut inputs = crate::hlk_preflight::PreflightInputs::default();
    let mut index = 1usize;
    while let Some(argument) = args.get(index) {
        let value = args
            .get(index + 1)
            .ok_or_else(|| format!("{argument} requires a value"))?;
        match argument.as_str() {
            "--inf-hygiene" => inputs.inf_hygiene = Some(value.clone()),
            "--pe-gate" => inputs.pe_gate = Some(value.clone()),
            "--driver-ver-stamped" => {
                inputs.driver_ver_stamped = Some(parse_yes_no(value, argument)?);
            }
            "--catalog-present" => {
                inputs.catalog_present = Some(parse_yes_no(value, argument)?);
            }
            "--signature-status" => inputs.signature_status = Some(value.clone()),
            "--playlist" => inputs.playlist = Some(value.clone()),
            other => return Err(format!("unexpected hlk preflight option {other:?}")),
        }
        index += 2;
    }
    let rows = crate::hlk_preflight::preflight_rows(&inputs);
    let playlist = crate::hlk_preflight::playlist_label(inputs.playlist.as_deref());
    if json {
        Ok(crate::json::hlk_preflight(
            &rows,
            &playlist,
            &crate::hlk_preflight::readiness_summary(&rows),
        ))
    } else {
        Ok(crate::hlk_preflight::render_text(&rows, &playlist))
    }
}
