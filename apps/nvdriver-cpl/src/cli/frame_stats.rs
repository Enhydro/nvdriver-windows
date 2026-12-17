pub(super) fn frame_stats_command(args: &[String], json: bool) -> Result<String, String> {
    if args.len() != 1 {
        return Err("usage: frame-stats <timestamp-fixture-file> [--json]".to_owned());
    }
    let path = &args[0];
    let text = std::fs::read_to_string(path).map_err(|error| format!("read {path}: {error}"))?;
    let stamps = crate::frame_stats::parse_frame_stamp_lines(&text)?;
    let stats = crate::frame_stats::estimate(&stamps);
    if json {
        Ok(crate::json::frame_stats(&stats))
    } else {
        Ok(stats.render_text())
    }
}
