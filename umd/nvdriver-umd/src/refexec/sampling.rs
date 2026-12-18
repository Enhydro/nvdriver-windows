use super::blend_depth::{to_byte, to_unit};
use super::*;

#[derive(Clone, Copy)]
pub(crate) struct SampleQuery {
    pub u: f32,
    pub v: f32,
    pub dudx: f32,
    pub dvdx: f32,
    pub dudy: f32,
    pub dvdy: f32,
    pub filter: u8,
    pub address: u8,
    pub bias: f32,
    pub explicit: Option<f32>,
    pub aniso: u8,
    pub border: [u8; 4],
    pub srgb: bool,
    pub mips: u8,
}

pub(crate) fn texture_lod(
    dudx: f32,
    dvdx: f32,
    dudy: f32,
    dvdy: f32,
    w: u32,
    h: u32,
    aniso: bool,
) -> f32 {
    let axis = |du: f32, dv: f32| {
        let x = du * w as f32;
        let y = dv * h as f32;
        let rho = (x * x + y * y).sqrt();
        if rho.is_finite() {
            rho
        } else {
            0.0
        }
    };
    let rho_x = axis(dudx, dvdx);
    let rho_y = axis(dudy, dvdy);
    let rho = if aniso {
        rho_x.min(rho_y)
    } else {
        rho_x.max(rho_y)
    };
    if rho <= 1.0 || !rho.is_finite() {
        0.0
    } else {
        rho.log2()
    }
}

pub(crate) fn sample_ref(tex: &Surface<'_>, query: SampleQuery) -> [f32; 4] {
    if tex.width == 0 || tex.height == 0 || !query.u.is_finite() || !query.v.is_finite() {
        return [0.0; 4];
    }
    let aniso = query.filter == 2 && query.aniso >= 2;
    let mut lod = query.explicit.unwrap_or_else(|| {
        texture_lod(
            query.dudx, query.dvdx, query.dudy, query.dvdy, tex.width, tex.height, aniso,
        )
    });
    if query.explicit.is_none() {
        lod += if query.bias.is_finite() {
            query.bias
        } else {
            0.0
        };
    }
    if !lod.is_finite() || lod < 0.0 {
        lod = 0.0;
    }
    let levels = u32::from(query.mips.clamp(1, 4));
    let level = (lod.floor() as u32).min(levels.saturating_sub(1));
    if level == 0 && query.filter <= 1 && query.address <= 2 && !query.srgb && !aniso {
        return to_unit(sample(tex, query.u, query.v, query.filter, query.address));
    }
    let Some((width, height, origin)) = mip_origin(tex, level) else {
        return [0.0; 4];
    };
    let filter = if query.filter == 0 { 0 } else { 1 };
    let first = filtered_mip(tex, origin, width, height, query, filter);
    if aniso {
        let (du, dv) = aniso_offset(query, tex.width, tex.height);
        let shifted = SampleQuery {
            u: query.u + du,
            v: query.v + dv,
            ..query
        };
        let second = filtered_mip(tex, origin, width, height, shifted, filter);
        let mut mixed = [0f32; 4];
        for lane in 0..4 {
            mixed[lane] = (first[lane] + second[lane]) * 0.5;
        }
        mixed
    } else {
        first
    }
}

pub(super) fn aniso_offset(query: SampleQuery, width: u32, height: u32) -> (f32, f32) {
    let rx = (query.dudx * width as f32).abs();
    let ry = (query.dvdy * height as f32).abs();
    if rx >= ry && width > 0 {
        (0.5 / width as f32, 0.0)
    } else if height > 0 {
        (0.0, 0.5 / height as f32)
    } else {
        (0.0, 0.0)
    }
}

pub(super) fn mip_origin(tex: &Surface<'_>, level: u32) -> Option<(u32, u32, usize)> {
    let bpp = tex.format.bytes_per_pixel() as usize;
    if level == 0 {
        return Some((tex.width, tex.height, 0));
    }
    if tex.pitch_bytes != tex.width.saturating_mul(tex.format.bytes_per_pixel()) {
        return None;
    }
    let mut width = tex.width;
    let mut height = tex.height;
    let mut origin = 0usize;
    for _ in 0..level {
        let bytes = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(bpp)?;
        origin = origin.checked_add(bytes)?;
        width = (width / 2).max(1);
        height = (height / 2).max(1);
    }
    Some((width, height, origin))
}

pub(super) fn filtered_mip(
    tex: &Surface<'_>,
    origin: usize,
    width: u32,
    height: u32,
    query: SampleQuery,
    filter: u8,
) -> [f32; 4] {
    if filter == 0 {
        if query.address == 3
            && (query.u < 0.0 || query.v < 0.0 || query.u >= 1.0 || query.v >= 1.0)
        {
            return decode_texel(query.border, false);
        }
        let x = map_texel(
            query.u,
            width,
            if query.address == 3 { 1 } else { query.address },
        );
        let y = map_texel(
            query.v,
            height,
            if query.address == 3 { 1 } else { query.address },
        );
        return decode_texel(read_mip(tex, origin, width, x, y), query.srgb);
    }
    let x = map_cont(
        query.u,
        width,
        if query.address == 3 { 1 } else { query.address },
    ) - 0.5;
    let y = map_cont(
        query.v,
        height,
        if query.address == 3 { 1 } else { query.address },
    ) - 0.5;
    if !x.is_finite() || !y.is_finite() {
        return [0.0; 4];
    }
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = (x - x0 as f32).clamp(0.0, 1.0);
    let fy = (y - y0 as f32).clamp(0.0, 1.0);
    let tap = |ix: i32, iy: i32| {
        decode_texel(
            read_address(
                tex,
                origin,
                width,
                height,
                ix,
                iy,
                query.address,
                query.border,
            ),
            query.srgb,
        )
    };
    let c00 = tap(x0, y0);
    let c10 = tap(x0.saturating_add(1), y0);
    let c01 = tap(x0, y0.saturating_add(1));
    let c11 = tap(x0.saturating_add(1), y0.saturating_add(1));
    let mut out = [0f32; 4];
    for ch in 0..4 {
        let top = c00[ch] * (1.0 - fx) + c10[ch] * fx;
        let bot = c01[ch] * (1.0 - fx) + c11[ch] * fx;
        out[ch] = top * (1.0 - fy) + bot * fy;
    }
    out
}

pub(super) fn decode_texel(px: [u8; 4], srgb: bool) -> [f32; 4] {
    let unit = to_unit(px);
    if srgb {
        [
            srgb_to_linear(unit[0]),
            srgb_to_linear(unit[1]),
            srgb_to_linear(unit[2]),
            unit[3],
        ]
    } else {
        unit
    }
}

pub(super) fn srgb_to_linear(value: f32) -> f32 {
    if !value.is_finite() || value <= 0.0 {
        return 0.0;
    }
    if value >= 1.0 {
        return 1.0;
    }
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

pub(super) fn read_mip(tex: &Surface<'_>, origin: usize, width: u32, x: u32, y: u32) -> [u8; 4] {
    let bpp = tex.format.bytes_per_pixel() as usize;
    let at = origin
        .saturating_add(
            (y as usize)
                .saturating_mul(width as usize)
                .saturating_mul(bpp),
        )
        .saturating_add((x as usize).saturating_mul(bpp));
    let mut raw = [0u8; 4];
    if let Some(src) = tex.data.get(at..at + bpp) {
        let n = bpp.min(4);
        raw[..n].copy_from_slice(&src[..n]);
    }
    unpack(tex.format, &raw)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn read_address(
    tex: &Surface<'_>,
    origin: usize,
    width: u32,
    height: u32,
    x: i32,
    y: i32,
    address: u8,
    border: [u8; 4],
) -> [u8; 4] {
    if address == 3 && (x < 0 || y < 0 || x as u32 >= width || y as u32 >= height) {
        return border;
    }
    let mode = if address == 3 { 1 } else { address };
    read_mip(
        tex,
        origin,
        width,
        index_mode(x, width, mode),
        index_mode(y, height, mode),
    )
}

pub(crate) fn sample(tex: &Surface<'_>, u: f32, v: f32, filter: u8, address: u8) -> [u8; 4] {
    if tex.width == 0 || tex.height == 0 || !u.is_finite() || !v.is_finite() {
        return [0, 0, 0, 0];
    }
    if filter == 0 {
        return fetch(
            tex,
            map_texel(u, tex.width, address),
            map_texel(v, tex.height, address),
        );
    }
    let x = map_cont(u, tex.width, address) - 0.5;
    let y = map_cont(v, tex.height, address) - 0.5;
    if !x.is_finite() || !y.is_finite() {
        return [0, 0, 0, 0];
    }
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = (x - x0).clamp(0.0, 1.0);
    let fy = (y - y0).clamp(0.0, 1.0);
    let c00 = to_unit(fetch_mode(tex, x0 as i32, y0 as i32, address));
    let c10 = to_unit(fetch_mode(
        tex,
        (x0 as i32).saturating_add(1),
        y0 as i32,
        address,
    ));
    let c01 = to_unit(fetch_mode(
        tex,
        x0 as i32,
        (y0 as i32).saturating_add(1),
        address,
    ));
    let c11 = to_unit(fetch_mode(
        tex,
        (x0 as i32).saturating_add(1),
        (y0 as i32).saturating_add(1),
        address,
    ));
    let mut out = [0u8; 4];
    for ch in 0..4 {
        let top = c00[ch] * (1.0 - fx) + c10[ch] * fx;
        let bot = c01[ch] * (1.0 - fx) + c11[ch] * fx;
        out[ch] = to_byte(top * (1.0 - fy) + bot * fy);
    }
    out
}

pub(super) fn map_texel(t: f32, size: u32, mode: u8) -> u32 {
    if size == 0 || !t.is_finite() {
        return 0;
    }
    let coord = map_cont(t, size, mode);
    let mut i = coord.floor() as i32;
    if !coord.is_finite() {
        return 0;
    }
    if coord >= size as f32 {
        i = size as i32 - 1;
    }
    index_mode(i, size, mode)
}

pub(super) fn map_cont(t: f32, size: u32, mode: u8) -> f32 {
    let s = size as f32;
    match mode {
        0 => wrap01(t) * s,
        2 => mirror01(t) * s,
        _ => t.clamp(0.0, 1.0) * s,
    }
}

pub(super) fn wrap01(t: f32) -> f32 {
    let x = t.rem_euclid(1.0);
    if x.is_finite() && (0.0..1.0).contains(&x) {
        x
    } else {
        0.0
    }
}

pub(super) fn mirror01(t: f32) -> f32 {
    let m = t.rem_euclid(2.0);
    if !m.is_finite() {
        return 0.0;
    }
    let x = if m <= 1.0 { m } else { 2.0 - m };
    if x >= 1.0 {
        0.0
    } else {
        x
    }
}

pub(crate) fn fetch(tex: &Surface<'_>, x: u32, y: u32) -> [u8; 4] {
    let bpp = tex.format.bytes_per_pixel() as usize;
    let at = (y as usize) * (tex.pitch_bytes as usize) + (x as usize) * bpp;
    let mut raw = [0u8; 4];
    if let Some(src) = tex.data.get(at..at + bpp) {
        let n = bpp.min(4);
        raw[..n].copy_from_slice(&src[..n]);
    }
    unpack(tex.format, &raw)
}

pub(super) fn fetch_mode(tex: &Surface<'_>, x: i32, y: i32, mode: u8) -> [u8; 4] {
    fetch(
        tex,
        index_mode(x, tex.width, mode),
        index_mode(y, tex.height, mode),
    )
}

pub(super) fn index_mode(i: i32, size: u32, mode: u8) -> u32 {
    if size == 0 || size > i32::MAX as u32 {
        return 0;
    }
    let n = size as i32;
    match mode {
        0 => {
            let mut m = i % n;
            if m < 0 {
                m += n;
            }
            m as u32
        }
        2 => {
            let period = n.saturating_mul(2).max(1);
            let mut m = i % period;
            if m < 0 {
                m += period;
            }
            if m >= n {
                (period - 1 - m) as u32
            } else {
                m as u32
            }
        }
        _ => i.clamp(0, n - 1) as u32,
    }
}

pub(super) fn unpack(format: Format, px: &[u8]) -> [u8; 4] {
    let b0 = px.first().copied().unwrap_or(0);
    let b1 = px.get(1).copied().unwrap_or(0);
    let b2 = px.get(2).copied().unwrap_or(0);
    let b3 = px.get(3).copied().unwrap_or(255);
    match format {
        Format::B8G8R8A8 => [b2, b1, b0, b3],
        _ => [b0, b1, b2, b3],
    }
}

pub(super) fn pack(format: Format, rgba: [u8; 4]) -> [u8; 4] {
    match format {
        Format::B8G8R8A8 => [rgba[2], rgba[1], rgba[0], rgba[3]],
        _ => rgba,
    }
}

pub(super) fn format_code(format: Format) -> u32 {
    match format {
        Format::B8G8R8A8 => 0,
        Format::R8G8B8A8 => 1,
        _ => 0xff,
    }
}

pub(super) fn read_u32(bytes: &[u8], at: usize) -> u32 {
    let mut raw = [0u8; 4];
    if let Some(src) = bytes.get(at..at + 4) {
        raw.copy_from_slice(src);
    }
    u32::from_le_bytes(raw)
}

pub(super) fn read_i32(bytes: &[u8], at: usize) -> i32 {
    read_u32(bytes, at) as i32
}

pub(super) fn read_f32(bytes: &[u8], at: usize) -> f32 {
    f32::from_le_bytes(read_u32(bytes, at).to_le_bytes())
}
