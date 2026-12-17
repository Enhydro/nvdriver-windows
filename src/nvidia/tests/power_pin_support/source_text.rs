//! Source-text helpers for host-only KMD pin tests.

/// Extract a brace-balanced item starting at `marker`, skipping comments
/// and string literals so braces inside docs/strings do not confuse it.
pub fn fn_block<'a>(src: &'a str, marker: &str) -> &'a str {
    let start = src
        .find(marker)
        .unwrap_or_else(|| panic!("marker not found: {marker}"));
    let bytes = src.as_bytes();
    let mut i = src[start..]
        .find('{')
        .map(|off| start + off)
        .unwrap_or_else(|| panic!("opening brace not found for: {marker}"));
    let mut depth = 0i32;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
            }
            b'"' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'"' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return &src[start..=i];
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    panic!("unterminated block for marker: {marker}");
}

/// Whitespace- and line-comment-insensitive rendering for stable pins.
pub fn squash(src: &str) -> String {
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
