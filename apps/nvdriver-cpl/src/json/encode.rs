use std::collections::BTreeMap;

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

pub(super) fn strings(values: &[String]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| quote(value))
            .collect::<Vec<_>>()
            .join(",")
    )
}

pub(super) fn number(value: Option<u32>) -> String {
    value.map_or_else(|| "null".to_owned(), |v| v.to_string())
}
pub(super) fn bool_opt(value: Option<bool>) -> String {
    value.map_or_else(|| "null".to_owned(), |v| v.to_string())
}
pub(super) fn settings(values: &BTreeMap<String, String>) -> String {
    format!(
        "{{{}}}",
        values
            .iter()
            .map(|(k, v)| format!("{}:{}", quote(k), quote(v)))
            .collect::<Vec<_>>()
            .join(",")
    )
}
pub(super) fn apps(values: &BTreeMap<String, BTreeMap<String, String>>) -> String {
    format!(
        "{{{}}}",
        values
            .iter()
            .map(|(k, v)| format!("{}:{}", quote(k), settings(v)))
            .collect::<Vec<_>>()
            .join(",")
    )
}
