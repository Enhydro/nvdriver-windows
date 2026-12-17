//! Deterministic transfer-curve math for `gamma_csc_model`.
//!
//! `core` has no `powf`, so the public sRGB (ITU-R BT.709) EOTF and
//! SMPTE ST 2084 / ITU-R BT.2100 PQ OETF are evaluated with a local
//! ln/exp2 polynomial in f32. Offline `[A]` model only; no VM/HW.

/// sRGB / ITU-R BT.709 EOTF: normalized encoded code `e` to linear light.
pub fn srgb_eotf(e: f32) -> f32 {
    if e <= 0.0 {
        0.0
    } else if e >= 1.0 {
        1.0
    } else if e <= 0.04045 {
        e / 12.92
    } else {
        pow_f32((e + 0.055) / 1.055, 2.4)
    }
}

/// SMPTE ST 2084 / ITU-R BT.2100 inverse EOTF (OETF), normalized so
/// `y = 1.0` corresponds to 10,000 nits.
pub fn pq_oetf(y: f32) -> f32 {
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 32.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 128.0;
    const C3: f32 = 2392.0 / 128.0;
    if y <= 0.0 {
        return 0.0;
    }
    if y >= 1.0 {
        return 1.0;
    }
    let ym1 = pow_f32(y, M1);
    let num = C1 + C2 * ym1;
    let den = 1.0 + C3 * ym1;
    pow_f32(num / den, M2).clamp(0.0, 1.0)
}

fn ln_mantissa(m: f32) -> f32 {
    // m in [0.707..1.414]: z = (m-1)/(m+1) has |z| <= 0.172, so the
    // atanh series converges quickly.
    let z = (m - 1.0) / (m + 1.0);
    let z2 = z * z;
    let mut term = z;
    let mut sum = z;
    let mut denom = 3.0f32;
    let mut i = 0;
    while i < 8 {
        term *= z2;
        sum += term / denom;
        denom += 2.0;
        i += 1;
    }
    2.0 * sum
}

fn log2_f32(x: f32) -> f32 {
    if x <= 0.0 {
        return f32::NEG_INFINITY;
    }
    let bits = x.to_bits();
    let mut exp = ((bits >> 23) & 0xff) as i32 - 127;
    let mantissa = f32::from_bits((bits & 0x007f_ffff) | 0x3f80_0000);
    let mut m = mantissa;
    if m > core::f32::consts::SQRT_2 {
        m *= 0.5;
        exp += 1;
    }
    (exp as f32) + ln_mantissa(m) * core::f32::consts::LOG2_E
}

fn exp2_f32(y: f32) -> f32 {
    if y <= -126.0 {
        return 0.0;
    }
    if y >= 127.0 {
        return f32::MAX;
    }
    let mut k = y as i32;
    if (k as f32) > y {
        k -= 1;
    }
    let frac = y - (k as f32);
    let u = frac * core::f32::consts::LN_2;
    let mut sum = 1.0f32;
    let mut term = 1.0f32;
    let mut n = 1u32;
    while n <= 8 {
        term = term * u / (n as f32);
        sum += term;
        n += 1;
    }
    let scale = f32::from_bits(((k + 127) as u32) << 23);
    sum * scale
}

fn pow_f32(x: f32, p: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    exp2_f32(log2_f32(x) * p)
}
