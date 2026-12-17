use super::*;

pub(super) fn hud_command(
    args: &[String],
    backend: &mut dyn GpuControlBackend,
    json: bool,
) -> Result<String, String> {
    if args != ["show".to_owned()] {
        return Err("usage: hud show [--json]".to_owned());
    }
    let source = if backend.is_mock() {
        crate::source::Source::Mock
    } else {
        crate::source::Source::BackendQuery
    };
    let (sample, stale) = match resolve_adapter(backend, None)
        .and_then(|adapter_id| backend.telemetry(adapter_id).map_err(display_error))
    {
        Ok(sample) => (sample, false),
        Err(_) => (Telemetry::default(), true),
    };
    let model = crate::hud::HudModel::from_telemetry(
        &sample,
        if stale {
            crate::source::Source::Unavailable
        } else {
            source
        },
        stale,
    );
    if json {
        Ok(crate::json::hud(&model))
    } else {
        Ok(model.render_lines().join("\n") + "\n")
    }
}
