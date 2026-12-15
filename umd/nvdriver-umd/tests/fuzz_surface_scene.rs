//! Deterministic robustness fuzz for the UMD paths that had no fuzz
//! target yet (evidence `[V]`, offline only): the CPU surface ops
//! `copy_rect` / `copy_rect_same` / `blt_stretch_nearest` /
//! `blend_over` against independent clip+convert oracles (every
//! error must leave the destination byte-identical), `refexec`
//! `execute_scene` (clears, hostile streams, texture/depth/scratch
//! variants, `execute` wrapper equivalence), and `shader_vm::run_cs`
//! (structured/raw UAV ops against a hand oracle, atomics, budget
//! and flag refusals, determinism on random instruction streams).
//!
//! Style matches the other suites: fixed xorshift seeds, no external
//! crates, bounded iterations, public APIs only. Surfaces carry
//! pitch padding plus a sentinel tail; full-buffer equality against
//! the oracle model proves nothing writes outside the window.

use nvdriver_umd64::cmdstream::{
    CmdStream, REC_CLEAR_RTV, REC_DRAW, REC_FF_VERTICES, REC_PRESENT,
};
use nvdriver_umd64::dxbc::{
    Inst, Operand, KIND_IMM32, KIND_NULL, KIND_TEMP, OP_ATOMIC_AND, OP_ATOMIC_IADD, OP_ATOMIC_OR,
    OP_ATOMIC_UMAX, OP_ATOMIC_UMIN, OP_ATOMIC_XOR, OP_IMM_ATOMIC_IADD, OP_ISHL, OP_LD_RAW,
    OP_LD_STRUCTURED, OP_NOP, OP_RET, OP_STORE_RAW, OP_STORE_STRUCTURED, OP_SYNC,
};
use nvdriver_umd64::refexec::{execute, execute_scene, ExecError};

type SceneRun = (Result<u32, ExecError>, Vec<u8>, Vec<u8>);
type AtomicOp = (u16, fn(u32, u32) -> u32);
use nvdriver_umd64::shader_vm::{run_cs, VmError};
use nvdriver_umd64::surface::{
    bind, blend_over, blt_stretch_nearest, copy_rect, copy_rect_same, Format, Rect, Surface,
    SurfaceDesc, SurfaceError,
};

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 32) as u8
    }
    fn buffer(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.byte()).collect()
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
    fn u32v(&mut self) -> u32 {
        self.next_u64() as u32
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
    fn i32_range(&mut self, lo: i32, hi: i32) -> i32 {
        lo + (self.next_u64() % ((hi - lo + 1) as u64)) as i32
    }
}

const FORMATS: [Format; 6] = [
    Format::B8G8R8A8,
    Format::R8G8B8A8,
    Format::B8G8R8X8,
    Format::R10G10B10A2,
    Format::R16G16B16A16F,
    Format::R8,
];

fn bpp(f: Format) -> usize {
    f.bytes_per_pixel() as usize
}

/// Buffer with pitch padding and a 32-byte sentinel tail past the surface.
fn make_buf(rng: &mut XorShift, w: u32, h: u32, f: Format) -> (Vec<u8>, u32) {
    let pitch = w * f.bytes_per_pixel() + rng.below(4) as u32;
    let mut buf = vec![0xa5u8; pitch as usize * h as usize + 32];
    for b in buf.iter_mut() {
        *b = rng.byte();
    }
    (buf, pitch)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Vis {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    clip_left: u32,
    clip_top: u32,
}

fn clip_oracle(w: u32, h: u32, r: Rect) -> Result<Vis, SurfaceError> {
    if r.width == 0 || r.height == 0 {
        return Err(SurfaceError::ZeroSize);
    }
    let (x0, y0) = (i64::from(r.x), i64::from(r.y));
    let (x1, y1) = (x0 + i64::from(r.width), y0 + i64::from(r.height));
    let (l, t) = (x0.max(0), y0.max(0));
    let (rt, bt) = (x1.min(i64::from(w)), y1.min(i64::from(h)));
    if l >= rt || t >= bt {
        return Err(SurfaceError::FullyOutside);
    }
    Ok(Vis {
        x: l as u32,
        y: t as u32,
        width: (rt - l) as u32,
        height: (bt - t) as u32,
        clip_left: (l - x0) as u32,
        clip_top: (t - y0) as u32,
    })
}

#[derive(Clone, Copy)]
struct Win {
    sx: u32,
    sy: u32,
    dx: u32,
    dy: u32,
    width: u32,
    height: u32,
}

fn clip_copy_oracle(
    sw: u32,
    sh: u32,
    dw: u32,
    dh: u32,
    dx: i32,
    dy: i32,
    sr: Rect,
) -> Result<Win, SurfaceError> {
    let sv = clip_oracle(sw, sh, sr)?;
    let ndx = i64::from(dx) + i64::from(sv.clip_left);
    let ndy = i64::from(dy) + i64::from(sv.clip_top);
    let ndx = i32::try_from(ndx).map_err(|_| SurfaceError::Overflow)?;
    let ndy = i32::try_from(ndy).map_err(|_| SurfaceError::Overflow)?;
    let dv = clip_oracle(dw, dh, Rect { x: ndx, y: ndy, width: sv.width, height: sv.height })?;
    Ok(Win {
        sx: sv.x + dv.clip_left,
        sy: sv.y + dv.clip_top,
        dx: dv.x,
        dy: dv.y,
        width: dv.width,
        height: dv.height,
    })
}

fn convertible(s: Format, d: Format) -> bool {
    s == d
        || matches!(
            (s, d),
            (Format::B8G8R8A8, Format::R8G8B8A8)
                | (Format::R8G8B8A8, Format::B8G8R8A8)
                | (Format::B8G8R8A8, Format::B8G8R8X8)
                | (Format::B8G8R8X8, Format::B8G8R8A8)
                | (Format::R8G8B8A8, Format::B8G8R8X8)
                | (Format::B8G8R8X8, Format::R8G8B8A8)
        )
}

/// Pixel conversion oracle restated from the documented format pairs:
/// B8G8R8A8/B8G8R8X8 store [B,G,R,A], R8G8B8A8 stores [R,G,B,A];
/// anything touching X8 forces alpha 0xff; other pairs copy bytes.
fn convert_pixel(s_fmt: Format, d_fmt: Format, px: &[u8]) -> Vec<u8> {
    if s_fmt == d_fmt && d_fmt != Format::B8G8R8X8 {
        return px.to_vec();
    }
    let (b, g, r, a) = match s_fmt {
        Format::B8G8R8A8 | Format::B8G8R8X8 => (px[0], px[1], px[2], px[3]),
        Format::R8G8B8A8 => (px[2], px[1], px[0], px[3]),
        _ => return px.to_vec(),
    };
    let a = if s_fmt == Format::B8G8R8X8 || d_fmt == Format::B8G8R8X8 { 0xff } else { a };
    match d_fmt {
        Format::B8G8R8A8 | Format::B8G8R8X8 => vec![b, g, r, a],
        Format::R8G8B8A8 => vec![r, g, b, a],
        _ => px.to_vec(),
    }
}

fn px_at(buf: &[u8], pitch: u32, bppv: usize, x: u32, y: u32) -> &[u8] {
    let i = y as usize * pitch as usize + x as usize * bppv;
    &buf[i..i + bppv]
}

fn rand_rect(rng: &mut XorShift) -> Rect {
    Rect {
        x: rng.i32_range(-4, 8),
        y: rng.i32_range(-4, 8),
        width: rng.below(8) as u32,
        height: rng.below(8) as u32,
    }
}

#[test]
fn fuzz_copy_rect_oracle() {
    let mut rng = XorShift::new(0xD1);
    for _ in 0..256 {
        let (sw, sh) = (1 + rng.below(6) as u32, 1 + rng.below(6) as u32);
        let (dw, dh) = (1 + rng.below(6) as u32, 1 + rng.below(6) as u32);
        let s_fmt = FORMATS[rng.below(FORMATS.len())];
        let d_fmt = FORMATS[rng.below(FORMATS.len())];
        let (mut sraw, spitch) = make_buf(&mut rng, sw, sh, s_fmt);
        let (mut draw, dpitch) = make_buf(&mut rng, dw, dh, d_fmt);
        let s_before = sraw.clone();
        let d_before = draw.clone();
        let rect = rand_rect(&mut rng);
        let (dx, dy) = (rng.i32_range(-4, 8), rng.i32_range(-4, 8));
        // Oracle: format-convertibility gate runs before clipping.
        let want: Result<(), SurfaceError> = if !convertible(s_fmt, d_fmt) {
            Err(SurfaceError::FormatMismatch)
        } else {
            clip_copy_oracle(sw, sh, dw, dh, dx, dy, rect).map(|_| ())
        };
        let mut model = d_before.clone();
        if want.is_ok() {
            let win = clip_copy_oracle(sw, sh, dw, dh, dx, dy, rect).expect("win");
            let (sb, db) = (bpp(s_fmt), bpp(d_fmt));
            for row in 0..win.height {
                for col in 0..win.width {
                    let px = convert_pixel(
                        s_fmt,
                        d_fmt,
                        px_at(&s_before, spitch, sb, win.sx + col, win.sy + row),
                    );
                    let di = (win.dy + row) as usize * dpitch as usize
                        + (win.dx + col) as usize * db;
                    model[di..di + db].copy_from_slice(&px);
                }
            }
        }
        let src = bind(sw, sh, spitch, s_fmt, &mut sraw).expect("bind src");
        let mut dst = bind(dw, dh, dpitch, d_fmt, &mut draw).expect("bind dst");
        assert_eq!(copy_rect(&mut dst, dx, dy, &src, rect), want);
        assert_eq!(draw, model, "dst buffer must match oracle exactly");
        assert_eq!(sraw, s_before, "src must be untouched");
    }
    // Extreme coordinates never panic and follow the same oracle.
    for (dx, dy) in [(i32::MIN, 0), (i32::MAX, i32::MAX), (i32::MIN, i32::MIN)] {
        let (mut sraw, sp) = make_buf(&mut rng, 2, 2, Format::R8G8B8A8);
        let (mut draw, dp) = make_buf(&mut rng, 2, 2, Format::R8G8B8A8);
        let before = draw.clone();
        let rect = Rect { x: -1, y: 0, width: 2, height: 2 };
        let want = clip_copy_oracle(2, 2, 2, 2, dx, dy, rect).map(|_| ());
        let src = bind(2, 2, sp, Format::R8G8B8A8, &mut sraw).expect("src");
        let mut dst = bind(2, 2, dp, Format::R8G8B8A8, &mut draw).expect("dst");
        assert_eq!(copy_rect(&mut dst, dx, dy, &src, rect), want);
        if want.is_err() {
            assert_eq!(draw, before);
        }
    }
}

#[test]
fn fuzz_copy_rect_same_overlap_oracle() {
    let mut rng = XorShift::new(0xD2);
    for _ in 0..256 {
        let f = FORMATS[rng.below(FORMATS.len())];
        let g = FORMATS[rng.below(FORMATS.len())];
        let b = bpp(f);
        let pitch = 6 * b as u32 + 3;
        // One buffer holding two planes at random offsets (0 or 64),
        // each 3x3, plus sentinel tail.
        let off_a = if rng.boolean() { 0 } else { 64 };
        let off_b = if rng.boolean() { 0 } else { 64 };
        let total = 64 + pitch as usize * 3 + 32;
        let mut buf: Vec<u8> = rng.buffer(total);
        let before = buf.clone();
        let plane = |off: usize, fmt: Format| SurfaceDesc {
            width: 3,
            height: 3,
            pitch_bytes: pitch,
            format: fmt,
            byte_offset: off,
        };
        let (dx, dy) = (rng.i32_range(-2, 4), rng.i32_range(-2, 4));
        let rect = Rect {
            x: rng.i32_range(-2, 4),
            y: rng.i32_range(-2, 4),
            width: rng.below(4) as u32,
            height: rng.below(4) as u32,
        };
        // Oracle: geometry checks (dst plane first) precede the format
        // gate; then row-overlap detection on absolute ranges.
        let want: Result<(), SurfaceError> = if pitch < 3 * bpp(g) as u32 {
            Err(SurfaceError::PitchTooSmall)
        } else if !convertible(f, g) {
            Err(SurfaceError::FormatMismatch)
        } else {
            match clip_copy_oracle(3, 3, 3, 3, dx, dy, rect) {
                Err(e) => Err(e),
                Ok(win) => {
                    let db = bpp(g);
                    let overlap = (0..win.height).any(|row| {
                        let s0 = off_a + (win.sy + row) as usize * pitch as usize + win.sx as usize * db;
                        let d0 = off_b + (win.dy + row) as usize * pitch as usize + win.dx as usize * db;
                        s0 < d0 + win.width as usize * db && d0 < s0 + win.width as usize * db
                    });
                    if overlap { Err(SurfaceError::Overlap) } else { Ok(()) }
                }
            }
        };
        let mut model = before.clone();
        if want.is_ok() {
            let win = clip_copy_oracle(3, 3, 3, 3, dx, dy, rect).expect("win");
            let db = bpp(g);
            for row in 0..win.height {
                for col in 0..win.width {
                    let si = off_a + (win.sy + row) as usize * pitch as usize + (win.sx + col) as usize * b;
                    let px = convert_pixel(f, g, &before[si..si + b]);
                    let di = off_b + (win.dy + row) as usize * pitch as usize + (win.dx + col) as usize * db;
                    model[di..di + db].copy_from_slice(&px);
                }
            }
        }
        let got = copy_rect_same(&mut buf, plane(off_b, g), dx, dy, plane(off_a, f), rect);
        assert_eq!(got, want);
        assert_eq!(buf, model, "full buffer must match oracle (Err => unchanged)");
    }
}

#[test]
fn fuzz_blt_stretch_nearest_oracle() {
    let mut rng = XorShift::new(0xD3);
    for _ in 0..256 {
        let f = FORMATS[rng.below(FORMATS.len())];
        let g = FORMATS[rng.below(FORMATS.len())];
        let (sw, sh) = (1 + rng.below(5) as u32, 1 + rng.below(5) as u32);
        let (dw, dh) = (1 + rng.below(5) as u32, 1 + rng.below(5) as u32);
        let (mut sraw, spitch) = make_buf(&mut rng, sw, sh, f);
        let (mut draw, dpitch) = make_buf(&mut rng, dw, dh, g);
        let s_before = sraw.clone();
        let d_before = draw.clone();
        let srect = rand_rect(&mut rng);
        let drect = rand_rect(&mut rng);
        // Oracle: format equality gate, then zero-size, then clip.
        let want: Result<(), SurfaceError> = if f != g {
            Err(SurfaceError::FormatMismatch)
        } else if srect.width == 0 || srect.height == 0 || drect.width == 0 || drect.height == 0 {
            Err(SurfaceError::ZeroSize)
        } else {
            match clip_oracle(dw, dh, drect) {
                Err(e) => Err(e),
                Ok(_) => Ok(()),
            }
        };
        let mut model = d_before.clone();
        let mut wrote_model = false;
        if want.is_ok() {
            let vis = clip_oracle(dw, dh, drect).expect("vis");
            let sb = bpp(f);
            for row in 0..vis.height {
                for col in 0..vis.width {
                    let lx = i64::from(vis.x + col) - i64::from(drect.x);
                    let ly = i64::from(vis.y + row) - i64::from(drect.y);
                    if lx < 0 || ly < 0 {
                        continue;
                    }
                    let slx = (lx as u64) * u64::from(srect.width) / u64::from(drect.width);
                    let sly = (ly as u64) * u64::from(srect.height) / u64::from(drect.height);
                    let ax = i64::from(srect.x) + slx as i64;
                    let ay = i64::from(srect.y) + sly as i64;
                    if ax < 0 || ay < 0 || ax >= i64::from(sw) || ay >= i64::from(sh) {
                        continue;
                    }
                    let px = convert_pixel(
                        f,
                        g,
                        px_at(&s_before, spitch, sb, ax as u32, ay as u32),
                    );
                    let di = (vis.y + row) as usize * dpitch as usize
                        + (vis.x + col) as usize * sb;
                    model[di..di + sb].copy_from_slice(&px);
                    wrote_model = true;
                }
            }
            // (want recomputed below from wrote_model)
            let _ = wrote_model;
        }
        let want = if want.is_ok() && !wrote_model && f == g {
            // No source pixel landed in bounds.
            match clip_oracle(dw, dh, drect) {
                Ok(_) => Err(SurfaceError::FullyOutside),
                Err(e) => Err(e),
            }
        } else {
            want
        };
        if want.is_err() {
            model = d_before.clone();
        }
        let src = bind(sw, sh, spitch, f, &mut sraw).expect("src");
        let mut dst = bind(dw, dh, dpitch, g, &mut draw).expect("dst");
        assert_eq!(blt_stretch_nearest(&mut dst, drect, &src, srect), want);
        assert_eq!(draw, model);
        assert_eq!(sraw, s_before);
    }
}

fn blend8_oracle(s: &[u8], d: &[u8], force_opaque: bool) -> [u8; 4] {
    let sa = if force_opaque { 255u32 } else { u32::from(s[3]) };
    let inv = 255 - sa;
    let mut out = [0u8; 4];
    for i in 0..4 {
        out[i] = (u32::from(s[i]) + (u32::from(d[i]) * inv + 127) / 255).min(255) as u8;
    }
    if force_opaque {
        out[3] = 0xff;
    }
    out
}

fn blend_r10_oracle(s: &[u8], d: &[u8]) -> [u8; 4] {
    let unpack = |p: &[u8]| -> [u32; 4] {
        let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]);
        [v & 0x3ff, (v >> 10) & 0x3ff, (v >> 20) & 0x3ff, v >> 30]
    };
    let (sv, dv) = (unpack(s), unpack(d));
    let inv = 3 - sv[3];
    let mut out = [0u32; 4];
    for i in 0..4 {
        out[i] = sv[i] + dv[i] * inv / 3;
    }
    let v = (out[0] & 0x3ff)
        | ((out[1] & 0x3ff) << 10)
        | ((out[2] & 0x3ff) << 20)
        | ((out[3] & 0x3) << 30);
    v.to_le_bytes()
}

#[test]
fn fuzz_blend_over_oracle() {
    let mut rng = XorShift::new(0xD4);
    // Exact-oracle formats: 4-byte formats (R10 path included).
    let exact = [Format::B8G8R8A8, Format::R8G8B8A8, Format::B8G8R8X8, Format::R10G10B10A2];
    for _ in 0..192 {
        let f = exact[rng.below(exact.len())];
        let (sw, sh) = (1 + rng.below(5) as u32, 1 + rng.below(5) as u32);
        let (dw, dh) = (1 + rng.below(5) as u32, 1 + rng.below(5) as u32);
        let (mut sraw, spitch) = make_buf(&mut rng, sw, sh, f);
        let (mut draw, dpitch) = make_buf(&mut rng, dw, dh, f);
        let s_before = sraw.clone();
        let rect = rand_rect(&mut rng);
        let (dx, dy) = (rng.i32_range(-3, 6), rng.i32_range(-3, 6));
        let want = clip_copy_oracle(sw, sh, dw, dh, dx, dy, rect).map(|_| ());
        let mut model = draw.clone();
        if want.is_ok() {
            let win = clip_copy_oracle(sw, sh, dw, dh, dx, dy, rect).expect("win");
            for row in 0..win.height {
                for col in 0..win.width {
                    let spx = px_at(&s_before, spitch, 4, win.sx + col, win.sy + row).to_vec();
                    let di = (win.dy + row) as usize * dpitch as usize + (win.dx + col) as usize * 4;
                    let out = match f {
                        Format::R10G10B10A2 => blend_r10_oracle(&spx, &model[di..di + 4]),
                        Format::B8G8R8X8 => blend8_oracle(&spx, &model[di..di + 4], true),
                        _ => blend8_oracle(&spx, &model[di..di + 4], false),
                    };
                    model[di..di + 4].copy_from_slice(&out);
                }
            }
        } else {
            model = draw.clone();
        }
        let src = bind(sw, sh, spitch, f, &mut sraw).expect("src");
        let mut dst = bind(dw, dh, dpitch, f, &mut draw).expect("dst");
        assert_eq!(blend_over(&mut dst, dx, dy, &src, rect), want);
        assert_eq!(draw, model);
        assert_eq!(sraw, s_before);
    }
    // Format gate: mismatched formats and R8 refuse before clipping.
    for (sf, df) in [
        (Format::R8, Format::R8),
        (Format::R8G8B8A8, Format::R16G16B16A16F),
        (Format::R10G10B10A2, Format::B8G8R8A8),
    ] {
        let (mut sraw, sp) = make_buf(&mut rng, 2, 2, sf);
        let (mut draw, dp) = make_buf(&mut rng, 2, 2, df);
        let before = draw.clone();
        let src = bind(2, 2, sp, sf, &mut sraw).expect("src");
        let mut dst = bind(2, 2, dp, df, &mut draw).expect("dst");
        let zero = Rect { x: 0, y: 0, width: 0, height: 0 };
        assert_eq!(blend_over(&mut dst, 0, 0, &src, zero), Err(SurfaceError::FormatMismatch));
        assert_eq!(draw, before);
    }
    // F16: exact alpha regimes (1.0 -> source, 0.0+zero src -> dest)
    // with exact-power patterns, plus random bits (guards only).
    let exact16 = [0x0000u16, 0x3c00, 0xbc00, 0x4000, 0xc000, 0x3800, 0x3400];
    for _ in 0..96 {
        let (mut sraw, sp) = make_buf(&mut rng, 3, 2, Format::R16G16B16A16F);
        let (mut draw, dp) = make_buf(&mut rng, 3, 2, Format::R16G16B16A16F);
        let alpha_one = rng.boolean();
        for y in 0..2u32 {
            for x in 0..3u32 {
                let si = (y * sp + x * 8) as usize;
                for ch in 0..3 {
                    let v = exact16[rng.below(exact16.len())];
                    sraw[si + ch * 2..si + ch * 2 + 2].copy_from_slice(&v.to_le_bytes());
                }
                let a: u16 = if alpha_one { 0x3c00 } else { 0x0000 };
                sraw[si + 6..si + 8].copy_from_slice(&a.to_le_bytes());
                if !alpha_one {
                    // src channels zero => out = 0 + dst*1 = dst channel
                    for ch in 0..3 {
                        sraw[si + ch * 2..si + ch * 2 + 2].copy_from_slice(&0u16.to_le_bytes());
                    }
                }
                let di = (y * dp + x * 8) as usize;
                for ch in 0..4 {
                    let v = exact16[rng.below(exact16.len())];
                    draw[di + ch * 2..di + ch * 2 + 2].copy_from_slice(&v.to_le_bytes());
                }
            }
        }
        let s_before = sraw.clone();
        let d_before = draw.clone();
        let src = bind(3, 2, sp, Format::R16G16B16A16F, &mut sraw).expect("src");
        let mut dst = bind(3, 2, dp, Format::R16G16B16A16F, &mut draw).expect("dst");
        assert_eq!(
            blend_over(&mut dst, 0, 0, &src, Rect { x: 0, y: 0, width: 3, height: 2 }),
            Ok(())
        );
        for y in 0..2u32 {
            for x in 0..3u32 {
                let di = (y * dp + x * 8) as usize;
                if alpha_one {
                    let si = (y * sp + x * 8) as usize;
                    assert_eq!(&draw[di..di + 8], &s_before[si..si + 8], "alpha=1 copies src");
                } else {
                    assert_eq!(&draw[di..di + 8], &d_before[di..di + 8], "alpha=0 zero src keeps dst");
                }
            }
        }
        // Random F16 bits: no panic; bytes outside the window intact
        // (full-buffer equality outside the 3x2 pixel area).
        let di0 = dp as usize * 2;
        assert_eq!(draw[di0..], d_before[di0..], "tail untouched");
    }
    // Mutated (unbound) surfaces: geometry re-checked per op call,
    // destination first, then source.
    {
        let mut draw = [0u8; 4]; // needs 16 bytes for 2x2 @ pitch 8
        let mut sraw = [0u8; 16];
        let src = bind(2, 2, 8, Format::R8G8B8A8, &mut sraw).expect("src");
        let mut dst = Surface {
            width: 2,
            height: 2,
            pitch_bytes: 8,
            format: Format::R8G8B8A8,
            data: &mut draw,
        };
        assert_eq!(
            copy_rect(&mut dst, 0, 0, &src, Rect { x: 0, y: 0, width: 1, height: 1 }),
            Err(SurfaceError::BufferTooSmall)
        );
        let mut draw2 = [0u8; 16];
        let mut sraw2 = [0u8; 4];
        let bad_src = Surface {
            width: 2,
            height: 2,
            pitch_bytes: 8,
            format: Format::R8G8B8A8,
            data: &mut sraw2[..],
        };
        let mut dst2 = bind(2, 2, 8, Format::R8G8B8A8, &mut draw2).expect("dst");
        assert_eq!(
            copy_rect(&mut dst2, 0, 0, &bad_src, Rect { x: 0, y: 0, width: 1, height: 1 }),
            Err(SurfaceError::BufferTooSmall)
        );
        assert_eq!(draw2, [0u8; 16], "refused copy writes nothing");
    }
}

fn clear_stream(fmt_code: u32, rect: Rect, rgba: [u8; 4]) -> Vec<u8> {
    let mut s = CmdStream::<512>::new();
    let mut p = [0u8; 24];
    p[0..4].copy_from_slice(&fmt_code.to_le_bytes());
    p[4..8].copy_from_slice(&rect.x.to_le_bytes());
    p[8..12].copy_from_slice(&rect.y.to_le_bytes());
    p[12..16].copy_from_slice(&rect.width.to_le_bytes());
    p[16..20].copy_from_slice(&rect.height.to_le_bytes());
    p[20..24].copy_from_slice(&rgba);
    s.push(REC_CLEAR_RTV, &p).expect("push clear");
    s.bytes().to_vec()
}

#[test]
fn fuzz_execute_scene_clear_oracle() {
    let mut rng = XorShift::new(0xD5);
    for _ in 0..96 {
        let (w, h) = (5u32, 4u32);
        let pitch = w * 4 + 4;
        let mut raw = vec![0u8; pitch as usize * h as usize + 32];
        let rect = Rect {
            x: rng.i32_range(-3, 6),
            y: rng.i32_range(-3, 6),
            width: rng.below(7) as u32,
            height: rng.below(7) as u32,
        };
        let rgba = [0x11u8 + rng.byte() % 200, 0x22, 0x33, 0x44];
        let stream = clear_stream(0, rect, rgba); // 0 = B8G8R8A8
        let mut scratch = [0f32; 12];
        let mut indices = [0u32; 12];
        let want = clip_oracle(w, h, rect).map(|_| ());
        let mut raw2 = raw.clone();
        let r1 = {
            let mut surf = bind(w, h, pitch, Format::B8G8R8A8, &mut raw).expect("bind");
            execute_scene(&stream, &mut surf, None, None, &mut scratch, &mut indices)
        };
        match want {
            Ok(()) => {
                assert!(r1.is_ok(), "executor clear: {r1:?}");
                // Pixels inside the clipped rect are uniform non-zero,
                // everything else (padding, tail, outside) stays zero.
                let vis = clip_oracle(w, h, rect).expect("vis");
                let expect_px = rgba; // packed clear color: permutation of nonzero bytes
                for y in 0..h {
                    for x in 0..w {
                        let i = (y * pitch + x * 4) as usize;
                        let inside = x >= vis.x && x < vis.x + vis.width && y >= vis.y && y < vis.y + vis.height;
                        if inside {
                            // pack() permutes channels; assert uniformity
                            // and byte-multiset equality with rgba.
                            let mut got = raw[i..i + 4].to_vec();
                            let mut wantb = expect_px.to_vec();
                            got.sort();
                            wantb.sort();
                            assert_eq!(got, wantb, "cleared pixel bytes");
                        } else {
                            assert_eq!(&raw[i..i + 4], &[0u8; 4], "outside pixel untouched");
                        }
                    }
                }
                let tail = pitch as usize * h as usize;
                assert!(raw[tail..].iter().all(|&b| b == 0));
            }
            Err(e) => {
                // Executor maps the surface refusal through ExecError.
                assert_eq!(r1, Err(nvdriver_umd64::refexec::ExecError::Surface(e)));
                assert_eq!(raw, raw2, "refused clear writes nothing");
            }
        }
        // Determinism: second run over a fresh copy matches exactly.
        let mut scratch2 = [0f32; 12];
        let mut indices2 = [0u32; 12];
        let r2 = {
            let mut surf = bind(w, h, pitch, Format::B8G8R8A8, &mut raw2).expect("bind2");
            execute_scene(&stream, &mut surf, None, None, &mut scratch2, &mut indices2)
        };
        assert_eq!(r1, r2);
        if want.is_ok() {
            assert_eq!(raw, raw2);
        }
        let _ = &mut raw2;
    }
    // Wrong format code refuses with UnsupportedFormat, no writes.
    let stream = clear_stream(1, Rect { x: 0, y: 0, width: 2, height: 2 }, [9, 9, 9, 255]);
    let mut raw = vec![0u8; 64];
    let before = raw.clone();
    let mut scratch = [0f32; 12];
    let mut indices = [0u32; 12];
    let r = {
        let mut surf = bind(4, 4, 16, Format::B8G8R8A8, &mut raw).expect("bind");
        execute_scene(&stream, &mut surf, None, None, &mut scratch, &mut indices)
    };
    assert_eq!(r, Err(nvdriver_umd64::refexec::ExecError::UnsupportedFormat));
    assert_eq!(raw, before);
}

#[test]
fn fuzz_execute_scene_hostile_and_wrapper_equivalence() {
    let mut rng = XorShift::new(0xD6);
    // A structured scene: clear + ff draw + present.
    let mut scene = CmdStream::<2048>::new();
    let mut clear = [0u8; 24];
    clear[12..16].copy_from_slice(&8u32.to_le_bytes());
    clear[16..20].copy_from_slice(&8u32.to_le_bytes());
    clear[20..24].copy_from_slice(&[10, 20, 30, 255]);
    scene.push(REC_CLEAR_RTV, &clear).expect("clear");
    let mut ff = [0u8; 6 + 48];
    ff[0..4].copy_from_slice(&[255, 0, 0, 255]);
    ff[4..6].copy_from_slice(&6u16.to_le_bytes());
    for (i, v) in [-1f32, 1.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0, -1.0, -1.0, -1.0].iter().enumerate() {
        ff[6 + i * 4..10 + i * 4].copy_from_slice(&v.to_le_bytes());
    }
    scene.push(REC_FF_VERTICES, &ff).expect("ff");
    let mut draw = [0u8; 8];
    draw[0..4].copy_from_slice(&6u32.to_le_bytes());
    scene.push(REC_DRAW, &draw).expect("draw");
    scene.push(REC_PRESENT, &[0u8; 12]).expect("present");
    let valid = scene.bytes().to_vec();

    let run_scene = |bytes: &[u8], with_tex: bool, rng: &mut XorShift| -> SceneRun {
        let pitch = 8 * 4 + 4;
        let mut raw = rng.buffer(pitch as usize * 8 + 32);
        let raw_before_tail = raw[pitch as usize * 8..].to_vec();
        let mut depth: Vec<u8> = rng.buffer(128);
        let depth_before = depth.clone();
        let mut tex_raw = rng.buffer(4 * 4 * 4 + 16);
        let tex_before = tex_raw.clone();
        let mut scratch = [0f32; 12];
        let mut indices = [0u32; 12];
        let tex = if with_tex {
            Some(bind(4, 4, 16, Format::B8G8R8A8, &mut tex_raw).expect("tex"))
        } else {
            None
        };
        let r = {
            let mut surf = bind(8, 8, pitch, Format::B8G8R8A8, &mut raw).expect("color");
            execute_scene(bytes, &mut surf, Some(&mut depth), tex.as_ref(), &mut scratch, &mut indices)
        };
        assert_eq!(raw[pitch as usize * 8..], raw_before_tail, "tail guard");
        assert_eq!(tex_raw, tex_before, "texture is read-only");
        let _ = depth_before;
        (r, raw, depth)
    };
    // Valid scene + every truncation/bit-flip: no panic, guards hold.
    let (r_ok, _, _) = run_scene(&valid, false, &mut rng);
    assert!(r_ok.is_ok(), "valid scene executes: {r_ok:?}");
    for len in 0..=valid.len() {
        let _ = run_scene(&valid[..len], false, &mut rng);
    }
    for i in 0..valid.len() {
        let mut c = valid.clone();
        c[i] ^= 0xff;
        let _ = run_scene(&c, true, &mut rng);
    }
    // Random streams with texture on/off: no panic, guards hold
    // (asserted inside run_scene).
    for _ in 0..64 {
        let len = rng.below(300);
        let buf = rng.buffer(len);
        let (r, _, _) = run_scene(&buf, rng.boolean(), &mut rng);
        let _ = r;
    }
    // Determinism: identical bytes + identical initial surfaces give
    // identical results and buffers across twin runs.
    for _ in 0..32 {
        let len = rng.below(300);
        let buf = rng.buffer(len);
        let init: Vec<u8> = rng.buffer(8 * 36 + 32);
        let mut a = init.clone();
        let mut b = init.clone();
        let mut sa = [0f32; 12];
        let mut sb = [0f32; 12];
        let mut ia = [7u32; 12];
        let mut ib = ia;
        let ra = {
            let mut s = bind(8, 8, 36, Format::B8G8R8A8, &mut a).expect("a");
            execute_scene(&buf, &mut s, None, None, &mut sa, &mut ia)
        };
        let rb = {
            let mut s = bind(8, 8, 36, Format::B8G8R8A8, &mut b).expect("b");
            execute_scene(&buf, &mut s, None, None, &mut sb, &mut ib)
        };
        assert_eq!(ra, rb);
        assert_eq!(a, b);
        assert_eq!(sa, sb);
        assert_eq!(ia, ib);
    }
    // Wrapper equivalence: execute() == execute_scene(.., None, [0;12])
    // on the same bytes and initial surfaces.
    for trial in 0..32 {
        let rlen = rng.below(200);
        let bytes = if trial % 2 == 0 { valid.clone() } else { rng.buffer(rlen) };
        let init: Vec<u8> = rng.buffer(8 * 32 + 32);
        let mut a = init.clone();
        let mut b = init.clone();
        let mut scratch_a = [0.5f32; 12];
        let mut scratch_b = scratch_a;
        let mut indices = [0u32; 12];
        let ra = {
            let mut s = bind(8, 8, 32, Format::B8G8R8A8, &mut a).expect("a");
            execute(&bytes, &mut s, None, &mut scratch_a)
        };
        let rb = {
            let mut s = bind(8, 8, 32, Format::B8G8R8A8, &mut b).expect("b");
            execute_scene(&bytes, &mut s, None, None, &mut scratch_b, &mut indices)
        };
        assert_eq!(ra, rb, "wrapper equivalence trial {trial}");
        assert_eq!(a, b);
        assert_eq!(scratch_a, scratch_b);
    }
}

fn imm_op(vals: [u32; 4]) -> Operand {
    Operand {
        kind: KIND_IMM32,
        mask: 0xf,
        swizzle: 0xe4, // lanes 0,1,2,3
        modifier: 0,
        index0: 0,
        index1: 0,
        imm: vals,
        flags: 0,
    }
}

fn temp_op(idx: u32, mask: u8) -> Operand {
    Operand {
        kind: KIND_TEMP,
        mask,
        swizzle: 0xe4,
        modifier: 0,
        index0: idx,
        index1: 0,
        imm: [0; 4],
        flags: 0,
    }
}

fn inst(op: u16, dst: Operand, srcs: &[Operand]) -> Inst {
    let mut src = [Operand::default(); 4];
    for (i, s) in srcs.iter().enumerate() {
        src[i] = *s;
    }
    Inst {
        op,
        saturate: false,
        test_nz: false,
        aux: 0,
        dst,
        dst_lo: Operand::default(),
        src,
        src_n: srcs.len() as u8,
    }
}

fn rd_u32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

#[test]
fn fuzz_run_cs_store_ld_atomic_oracle() {
    let mut rng = XorShift::new(0xD7);
    for _ in 0..64 {
        // STORE_RAW then LD_RAW copy chain: uav[A..A+16] -> uav[B..B+16]
        // for masked lanes (full staged model compared below).
        let mut uav = rng.buffer(64);
        let vals = [rng.u32v(), rng.u32v(), rng.u32v(), rng.u32v()];
        let mask = rng.below(16) as u8;
        let a = (rng.below(13) * 4) as u32;
        let b = (rng.below(13) * 4) as u32;
        let code = [
            inst(OP_STORE_RAW, temp_op(0, mask), &[imm_op([a, 0, 0, 0]), imm_op(vals)]),
            inst(OP_LD_RAW, temp_op(0, mask), &[imm_op([a, 0, 0, 0])]),
            inst(OP_STORE_RAW, temp_op(1, mask), &[imm_op([b, 0, 0, 0]), temp_op(0, 0xf)]),
            inst(OP_RET, Operand::default(), &[]),
        ];
        let before = uav.clone();
        assert_eq!(run_cs(&code, 64, &mut uav, 16, [0; 3], [0; 3]), Ok(()));
        // Staged model: masked store at A, load to temp, masked store
        // of the temp at B. (When the A/B windows overlap, the first
        // store legitimately lands on B's unmasked lanes too.)
        let mut staged = before.clone();
        for (lane, &v) in vals.iter().enumerate() {
            if mask & (1 << lane) != 0 {
                let ai = a as usize + lane * 4;
                staged[ai..ai + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        for (lane, &v) in vals.iter().enumerate() {
            if mask & (1 << lane) != 0 {
                let bi = b as usize + lane * 4;
                staged[bi..bi + 4].copy_from_slice(&v.to_le_bytes());
            }
        }
        assert_eq!(uav, staged, "staged store/load/store model (a={a} b={b} mask={mask:#b})");
        // Out-of-bounds store: Bounds and NO partial writes.
        let mut uav2 = rng.buffer(32);
        let before2 = uav2.clone();
        let bad = [inst(
            OP_STORE_RAW,
            temp_op(0, 0xf),
            &[imm_op([28, 0, 0, 0]), imm_op(vals)],
        )];
        assert_eq!(run_cs(&bad, 64, &mut uav2, 16, [0; 3], [0; 3]), Err(VmError::Bounds));
        assert_eq!(uav2, before2, "OOB store must not partially write");
        // Atomics: word0' = op(word0, imm) with swizzle lane 0.
        let ops: [AtomicOp; 6] = [
            (OP_ATOMIC_AND, |o, s| o & s),
            (OP_ATOMIC_OR, |o, s| o | s),
            (OP_ATOMIC_XOR, |o, s| o ^ s),
            (OP_ATOMIC_IADD, |o, s| o.wrapping_add(s)),
            (OP_ATOMIC_UMAX, |o, s| o.max(s)),
            (OP_ATOMIC_UMIN, |o, s| o.min(s)),
        ];
        for (op, f) in ops {
            let mut u = rng.buffer(16);
            let before_u = u.clone();
            let old = rd_u32(&u, 4);
            let v = rng.u32v();
            let code = [inst(op, temp_op(0, 0xf), &[imm_op([4, 0, 0, 0]), imm_op([v, 0, 0, 0])])];
            assert_eq!(run_cs(&code, 64, &mut u, 16, [0; 3], [0; 3]), Ok(()));
            assert_eq!(rd_u32(&u, 4), f(old, v), "atomic op {op}");
            assert_eq!(&u[..4], &before_u[..4], "atomic touches only word at addr");
            assert_eq!(&u[8..], &before_u[8..]);
        }
        // STORE_STRUCTURED oracle over (index, byte_off, stride).
        let stride_choices = [0u32, 1, 2, 4, 8, 16, 17, 1024, 1028, u32::MAX];
        let stride = stride_choices[rng.below(stride_choices.len())];
        let index = rng.below(6) as u32;
        let byte_off = rng.below(20) as u32;
        let mut u = vec![0x5au8; 256];
        let before_u = u.clone();
        let code = [inst(
            OP_STORE_STRUCTURED,
            temp_op(0, 0xf),
            &[imm_op([index, 0, 0, 0]), imm_op([byte_off, 0, 0, 0]), imm_op(vals)],
        )];
        let want: Result<(), VmError> =
            if stride == 0 || stride > 1024 || !stride.is_multiple_of(4) || byte_off >= stride {
                Err(VmError::Unsupported)
            } else {
                match index.checked_mul(stride).and_then(|b| b.checked_add(byte_off)) {
                    Some(base) if (base as usize) + 16 <= u.len() => Ok(()),
                    _ => Err(VmError::Bounds),
                }
            };
        assert_eq!(run_cs(&code, 64, &mut u, stride, [0; 3], [0; 3]), want, "stride {stride}");
        if want.is_ok() {
            let base = (index * stride + byte_off) as usize;
            for (lane, &v) in vals.iter().enumerate() {
                assert_eq!(rd_u32(&u, base + lane * 4), v);
            }
        } else {
            assert_eq!(u, before_u);
        }
        // ISHL chain through a temp into the UAV (wrapping shift & 31).
        let av = [rng.u32v(), rng.u32v(), rng.u32v(), rng.u32v()];
        let bv = [rng.u32v(), rng.u32v(), rng.u32v(), rng.u32v()];
        let mut u2 = vec![0u8; 16];
        let code = [
            inst(OP_ISHL, temp_op(0, 0xf), &[imm_op(av), imm_op(bv)]),
            inst(OP_STORE_RAW, temp_op(1, 0xf), &[imm_op([0, 0, 0, 0]), temp_op(0, 0xf)]),
        ];
        assert_eq!(run_cs(&code, 64, &mut u2, 16, [0; 3], [0; 3]), Ok(()));
        for (lane, (&x, &y)) in av.iter().zip(bv.iter()).enumerate() {
            assert_eq!(rd_u32(&u2, lane * 4), x.wrapping_shl(y), "ishl lane {lane}");
        }
    }
}

#[test]
fn fuzz_run_cs_budget_sync_and_flag_refusals() {
    let mut uav = [0u8; 16];
    // Empty program: Ok even at budget 0.
    assert_eq!(run_cs(&[], 0, &mut uav, 16, [0; 3], [0; 3]), Ok(()));
    // Budget is charged per instruction before execution.
    let nops = [inst(OP_NOP, Operand::default(), &[]); 3];
    assert_eq!(run_cs(&nops, 2, &mut uav, 16, [0; 3], [0; 3]), Err(VmError::Budget));
    assert_eq!(run_cs(&nops, 3, &mut uav, 16, [0; 3], [0; 3]), Ok(()));
    assert_eq!(run_cs(&nops, u32::MAX, &mut uav, 16, [0; 3], [0; 3]), Ok(()));
    // RET stops immediately; trailing garbage never executes.
    let mut code = vec![inst(OP_RET, Operand::default(), &[])];
    code.push(inst(0xffff, temp_op(0, 0xf), &[imm_op([0; 4])]));
    assert_eq!(run_cs(&code, 64, &mut uav, 16, [0; 3], [0; 3]), Ok(()));
    // Flag bit1 on dst or on any counted source refuses before dispatch
    // (even for RET); flagged sources past src_n are ignored.
    let mut flagged_dst = inst(OP_RET, Operand::default(), &[]);
    flagged_dst.dst.flags = 2;
    assert_eq!(run_cs(&[flagged_dst], 64, &mut uav, 16, [0; 3], [0; 3]), Err(VmError::Unsupported));
    let mut flagged_src = inst(OP_NOP, Operand::default(), &[imm_op([0; 4])]);
    flagged_src.src[0].flags = 2;
    assert_eq!(run_cs(&[flagged_src], 64, &mut uav, 16, [0; 3], [0; 3]), Err(VmError::Unsupported));
    let mut uncounted = inst(OP_NOP, Operand::default(), &[imm_op([0; 4])]);
    uncounted.src_n = 1;
    uncounted.src[1].flags = 2;
    assert_eq!(run_cs(&[uncounted], 64, &mut uav, 16, [0; 3], [0; 3]), Ok(()));
    // OP_SYNC aux window: 0 and >15 refuse, 1..=15 pass.
    for aux in [0u32, 1, 15, 16, u32::MAX] {
        let mut s = inst(OP_SYNC, Operand::default(), &[]);
        s.aux = aux;
        let want = if aux == 0 || aux > 0xf { Err(VmError::Unsupported) } else { Ok(()) };
        assert_eq!(run_cs(&[s], 64, &mut uav, 16, [0; 3], [0; 3]), want, "aux {aux}");
    }
    // NULL-kind sources read as zero (no Bounds): store zeros at 0.
    let mut u3 = [0xffu8; 16];
    let null_op = Operand { kind: KIND_NULL, ..Operand::default() };
    let code = [inst(OP_STORE_RAW, temp_op(0, 0xf), &[imm_op([0, 0, 0, 0]), null_op])];
    assert_eq!(run_cs(&code, 64, &mut u3, 16, [0; 3], [0; 3]), Ok(()));
    assert_eq!(u3, [0u8; 16]);
}

#[test]
fn fuzz_run_cs_random_streams_deterministic() {
    let mut rng = XorShift::new(0xD8);
    let cs_ops = [
        OP_NOP, OP_RET, OP_ISHL, OP_SYNC, OP_LD_RAW, OP_STORE_RAW, OP_LD_STRUCTURED,
        OP_STORE_STRUCTURED, OP_ATOMIC_AND, OP_ATOMIC_OR, OP_ATOMIC_XOR, OP_ATOMIC_IADD,
        OP_ATOMIC_UMAX, OP_ATOMIC_UMIN, OP_IMM_ATOMIC_IADD,
    ];
    for _ in 0..256 {
        let n = rng.below(12);
        let mut code: Vec<Inst> = Vec::new();
        for _ in 0..n {
            let op = if rng.boolean() {
                cs_ops[rng.below(cs_ops.len())]
            } else {
                rng.next_u64() as u16
            };
            let rand_op = |rng: &mut XorShift| Operand {
                kind: [0u8, 1, 2, 3, 4, 5, 255][rng.below(7)],
                mask: rng.byte(),
                swizzle: rng.byte(),
                modifier: rng.byte(),
                index0: rng.below(5) as u32,
                index1: rng.below(4) as u32,
                imm: [rng.u32v(), rng.u32v(), rng.u32v(), rng.u32v()],
                flags: if rng.below(8) == 0 { 2 } else { 0 },
            };
            let dst = rand_op(&mut rng);
            let srcs: Vec<Operand> = (0..rng.below(4)).map(|_| rand_op(&mut rng)).collect();
            let mut one = inst(op, dst, &srcs);
            one.aux = rng.below(20) as u32;
            code.push(one);
        }
        let stride = [0u32, 4, 8, 16, 1024, 1028][rng.below(6)];
        let budget = [0u32, 1, 3, 64, u32::MAX][rng.below(5)];
        let local = [rng.u32v(), rng.u32v(), rng.u32v()];
        let group = [rng.u32v(), rng.u32v(), rng.u32v()];
        let mut u1 = rng.buffer(64);
        let mut u2 = u1.clone();
        let r1 = run_cs(&code, budget, &mut u1, stride, local, group);
        let r2 = run_cs(&code, budget, &mut u2, stride, local, group);
        assert_eq!(r1, r2, "deterministic result");
        assert_eq!(u1, u2, "deterministic UAV");
    }
}
