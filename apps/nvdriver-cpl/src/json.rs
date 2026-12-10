//! Minimal dependency-free JSON encoding helpers for CLI responses.

pub fn quote(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);
    output.push('"');
    for ch in value.chars() {
        match ch {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            c if c < ' ' => output.push_str(&format!("\\u{:04x}", c as u32)),
            c => output.push(c),
        }
    }
    output.push('"');
    output
}

pub fn command_result(command: &str, output: &str) -> String {
    let lines = output.lines().map(quote).collect::<Vec<_>>().join(",");
    format!(
        "{{\"command\":{},\"output\":{},\"lines\":[{}]}}\n",
        quote(command),
        quote(output),
        lines
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_json_control_characters() {
        assert_eq!(quote("a\"\\\n\t"), "\"a\\\"\\\\\\n\\t\"");
        assert!(command_result("info", "{}").starts_with("{\"command\":\"info\""));
    }
}
