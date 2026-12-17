//! Pure, idempotent path redaction for exported diagnostics text.

/// Redaction configuration and path redaction helper.
///
/// Generic patterns cover Windows user-profile paths (`\Users\<name>`,
/// `\Documents and Settings\<name>`), Unix home paths (`/home/<name>`,
/// `/Users/<name>`), and UNC paths (`\\host\share`, `//host/share`).
/// Explicit `user_names` and `host_names` additionally redact matching path
/// segments case-insensitively. Redaction is idempotent: a second pass over
/// already-redacted text reports zero replacements.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Redactor {
    pub user_names: Vec<String>,
    pub host_names: Vec<String>,
}

impl Redactor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_names(
        user_names: impl IntoIterator<Item = String>,
        host_names: impl IntoIterator<Item = String>,
    ) -> Self {
        Self {
            user_names: user_names.into_iter().collect(),
            host_names: host_names.into_iter().collect(),
        }
    }

    /// Return `(redacted_text, replacements_applied)`.
    pub fn redact(&self, input: &str) -> (String, usize) {
        let (after_users, users_count) = replace_after_keywords(
            input,
            &["documents and settings", "users", "home"],
            "<user>",
        );
        let (after_unc, host_count) = replace_unc_hosts(&after_users, "<host>");
        let (after_known_users, known_users_count) =
            replace_exact_segments(&after_unc, &self.user_names, "<user>");
        let (after_known_hosts, known_hosts_count) =
            replace_exact_segments(&after_known_users, &self.host_names, "<host>");
        (
            after_known_hosts,
            users_count + host_count + known_users_count + known_hosts_count,
        )
    }
}

/// Redact one text value with the default pattern set.
pub fn redact_text(input: &str) -> (String, usize) {
    Redactor::default().redact(input)
}

/// Redact one text value with explicit user/host names as well.
pub fn redact_text_with_config(input: &str, redactor: &Redactor) -> (String, usize) {
    redactor.redact(input)
}

fn apply_replacements(input: &str, replacements: &[(usize, usize, &str)]) -> String {
    if replacements.is_empty() {
        return input.to_owned();
    }
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0usize;
    for (start, end, token) in replacements {
        if *start < cursor {
            continue;
        }
        if let Some(head) = input.get(cursor..*start) {
            output.push_str(head);
        } else {
            continue;
        }
        output.push_str(token);
        cursor = *end;
    }
    if let Some(rest) = input.get(cursor..) {
        output.push_str(rest);
    }
    output
}

fn is_separator(byte: u8) -> bool {
    byte == b'/' || byte == b'\\'
}

fn is_segment_terminator(byte: u8) -> bool {
    matches!(
        byte,
        b';' | b'"' | b'\'' | b'<' | b'>' | b'|' | b'\r' | b'\n' | 0
    )
}

fn is_host_terminator(byte: u8) -> bool {
    is_segment_terminator(byte) || byte.is_ascii_whitespace()
}

fn replace_after_keywords(input: &str, keywords: &[&str], token: &str) -> (String, usize) {
    if input.is_empty() {
        return (String::new(), 0);
    }
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut replacements = Vec::new();
    let mut index = 0usize;
    while index < input.len() {
        if !input.is_char_boundary(index) {
            index += 1;
            continue;
        }
        let mut advanced = false;
        for keyword in keywords {
            if !lower
                .get(index..)
                .is_some_and(|rest| rest.starts_with(keyword))
            {
                continue;
            }
            if index > 0
                && bytes
                    .get(index - 1)
                    .is_some_and(|byte| !is_separator(*byte))
            {
                continue;
            }
            let after = index + keyword.len();
            if bytes.get(after).is_none_or(|byte| !is_separator(*byte)) {
                continue;
            }
            let segment_start = after + 1;
            if bytes
                .get(segment_start)
                .is_none_or(|byte| is_separator(*byte))
            {
                continue;
            }
            let mut segment_end = segment_start;
            while bytes
                .get(segment_end)
                .is_some_and(|byte| !is_separator(*byte) && !is_segment_terminator(*byte))
            {
                segment_end += 1;
            }
            if segment_end == segment_start {
                continue;
            }
            let Some(segment) = input.get(segment_start..segment_end) else {
                continue;
            };
            if segment != token {
                replacements.push((segment_start, segment_end, token));
            }
            index = segment_end;
            advanced = true;
            break;
        }
        if !advanced {
            index += input
                .get(index..)
                .and_then(|rest| rest.chars().next())
                .map_or(1, char::len_utf8);
        }
    }
    let count = replacements.len();
    (apply_replacements(input, &replacements), count)
}

fn replace_unc_hosts(input: &str, token: &str) -> (String, usize) {
    if input.is_empty() {
        return (String::new(), 0);
    }
    let bytes = input.as_bytes();
    let mut replacements = Vec::new();
    let mut index = 0usize;
    while index < input.len() {
        if !input.is_char_boundary(index) {
            index += 1;
            continue;
        }
        let rest = bytes.get(index..).unwrap_or(&[]);
        let double_backslash = rest.starts_with(b"\\\\");
        let double_slash = rest.starts_with(b"//");
        if !double_backslash && !double_slash {
            index += input
                .get(index..)
                .and_then(|rest| rest.chars().next())
                .map_or(1, char::len_utf8);
            continue;
        }
        let previous = if index == 0 {
            None
        } else {
            bytes.get(index - 1).copied()
        };
        if double_slash
            && previous.is_some_and(|byte| {
                byte == b':' || byte == b'/' || byte == b'\\' || byte.is_ascii_alphanumeric()
            })
        {
            index += 1;
            continue;
        }
        if double_backslash && previous == Some(b'\\') {
            index += 1;
            continue;
        }
        let host_start = index + 2;
        if host_start >= bytes.len() {
            break;
        }
        let mut host_end = host_start;
        while bytes
            .get(host_end)
            .is_some_and(|byte| !is_separator(*byte) && !is_host_terminator(*byte))
        {
            host_end += 1;
        }
        if host_end == host_start {
            index = host_start;
            continue;
        }
        let Some(host) = input.get(host_start..host_end) else {
            continue;
        };
        if host != token && host != "?" && host != "." {
            replacements.push((host_start, host_end, token));
        }
        index = host_end;
    }
    let count = replacements.len();
    (apply_replacements(input, &replacements), count)
}

fn replace_exact_segments(input: &str, names: &[String], token: &str) -> (String, usize) {
    if input.is_empty() || names.is_empty() {
        return (input.to_owned(), 0);
    }
    let bytes = input.as_bytes();
    let mut replacements = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        while bytes.get(index).is_some_and(|byte| is_separator(*byte)) {
            index += 1;
        }
        let start = index;
        while bytes.get(index).is_some_and(|byte| !is_separator(*byte)) {
            index += 1;
        }
        let end = index;
        if end == start {
            break;
        }
        let segment = input.get(start..end).unwrap_or("");
        if segment != token
            && names
                .iter()
                .any(|name| !name.is_empty() && segment.eq_ignore_ascii_case(name))
        {
            replacements.push((start, end, token));
        }
    }
    let count = replacements.len();
    (apply_replacements(input, &replacements), count)
}
