//! Shared source fixtures and text-normalization helpers for the display
//! wiring pin modules. `[A]`/`[V]` offline only.

pub(crate) fn dxgk_rs() -> &'static str {
    crate::source_pins::source("kernel-wddm/src/dxgk.rs")
}
pub(crate) fn display_state_rs() -> &'static str {
    crate::source_pins::source("kernel-wddm/src/display_state.rs")
}
pub(crate) fn display_hooks_rs() -> &'static str {
    crate::source_pins::source("kernel-wddm/src/dxgk/display_hooks.rs")
}

/// Strip comments and string contents so source pins match code tokens only.
pub(crate) fn normalized_code(src: &str) -> String {
    let bytes: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let mut depth = 0usize;
    while i < bytes.len() {
        let c = bytes[i];
        let n = bytes.get(i + 1).copied();
        if depth > 0 {
            if c == '/' && n == Some('*') {
                depth += 1;
                i += 2;
            } else if c == '*' && n == Some('/') {
                depth -= 1;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if c == '/' && n == Some('/') {
            while i < bytes.len() && bytes[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && n == Some('*') {
            depth = 1;
            i += 2;
            continue;
        }
        if c == '"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == '\\' {
                    i += 2;
                } else if bytes[i] == '"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if c == '\'' {
            let looks_char = matches!((n, bytes.get(i + 2)), (Some('\\'), _) | (_, Some('\'')));
            if looks_char {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == '\\' {
                        i += 2;
                    } else if bytes[i] == '\'' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                continue;
            }
            out.push(c);
            i += 1;
            continue;
        }
        if !c.is_whitespace() {
            out.push(c);
        }
        i += 1;
    }
    out
}

pub(crate) fn handler_body<'a>(src: &'a str, signature: &str) -> &'a str {
    let start = src.find(signature).expect("handler signature missing");
    let rest = &src[start..];
    let end = ["\nunsafe extern", "\npub(in crate::dxgk) unsafe extern"]
        .iter()
        .filter_map(|needle| rest.find(needle))
        .min()
        .unwrap_or(rest.len());
    &rest[..end]
}

/// Normalized body keeps byte-string tag literals readable for tag pins.
pub(crate) fn body_with_tags(src: &str, signature: &str) -> String {
    let raw = handler_body(src, signature);
    // Keep b"..." tag literals, blank everything else via normalized_code on
    // the surrounding pieces.
    let mut out = String::new();
    let mut rest = raw;
    while let Some(idx) = rest.find("b\"") {
        out.push_str(&normalized_code(&rest[..idx]));
        let after = &rest[idx + 2..];
        let close = after.find('"').expect("unterminated tag literal");
        out.push_str(&format!("b\"{}\"", &after[..close]));
        rest = &after[close + 1..];
    }
    out.push_str(&normalized_code(rest));
    out
}

// ---------------------------------------------------------------------------
// WI-1: EDID retention + multi-block QueryDeviceDescriptor serving (C3)
// ---------------------------------------------------------------------------

pub(crate) fn fix_edid_checksum(block: &mut [u8; 128]) {
    let mut sum: u32 = 0;
    for &b in block.iter().take(127) {
        sum = sum.wrapping_add(u32::from(b));
    }
    block[127] = 0u8.wrapping_sub((sum & 0xff) as u8);
}

/// Build a minimal 1-block EDID with one preferred DTD at byte 54.
#[allow(clippy::too_many_arguments)]
pub(crate) fn edid_with_one_dtd(
    pclk_khz: u32,
    w: u32,
    h: u32,
    hblank: u32,
    hso: u32,
    hsw: u32,
    vblank: u32,
    vso: u32,
    vsw: u32,
) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
    b[18] = 1;
    b[19] = 4;
    b[20] = 0xa5;
    b[24] = 0x06;
    let raw = (pclk_khz / 10) as u16;
    b[54..56].copy_from_slice(&raw.to_le_bytes());
    b[56] = (w & 0xff) as u8;
    b[57] = (hblank & 0xff) as u8;
    b[58] = ((((w >> 8) & 0xf) << 4) | ((hblank >> 8) & 0xf)) as u8;
    b[59] = (h & 0xff) as u8;
    b[60] = (vblank & 0xff) as u8;
    b[61] = ((((h >> 8) & 0xf) << 4) | ((vblank >> 8) & 0xf)) as u8;
    b[62] = (hso & 0xff) as u8;
    b[63] = (hsw & 0xff) as u8;
    b[64] = (((vso & 0xf) << 4) | (vsw & 0xf)) as u8;
    b[65] = ((((hso >> 8) & 0x3) << 6)
        | (((hsw >> 8) & 0x3) << 4)
        | (((vso >> 4) & 0x3) << 2)
        | ((vsw >> 4) & 0x3)) as u8;
    b[71] = 0x06;
    fix_edid_checksum(&mut b);
    b
}
