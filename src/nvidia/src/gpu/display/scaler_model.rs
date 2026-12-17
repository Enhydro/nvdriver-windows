//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` display scaling viewport
//! geometry model: stretched, centered, aspect-fit, and integer scaling.
//!
//! This module computes viewport rectangles only. It emits no EVO
//! register constants and authorizes no hardware programming or filter
//! claim. Public sources: MS Learn WDDM VidPn present-path scaling
//! concepts and the repo's `vidpn_model::Scaling` enum (numeric WDK
//! values UNVERIFIED). Integer scaling is treated as a geometry mode
//! only: whether the EVO output scaler can guarantee nearest-neighbour
//! sampling end-to-end is UNVERIFIED/OPEN, so callers must not advertise
//! an "integer" image-quality claim until that filter path is pinned.
//!
//! All math is exact integer arithmetic (no floats, no heap, no unsafe).
//! Geometry is progressive-only; interlaced sources stay rejected by the
//! mode-change matrix, and rotation x integer scaling is deliberately
//! out of scope (OPEN).
//!
//! Evidence: every row `[A]` static analysis only. No VM/HW execution.

/// Source/target raster dimensions in pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

/// Viewport rectangle inside the target raster (top-left origin).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Viewport {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Viewport {
    /// True when the viewport is non-empty and fully inside `target`.
    pub fn fits_within(&self, target: Size) -> bool {
        if self.width == 0 || self.height == 0 {
            return false;
        }
        let right = u64::from(self.x) + u64::from(self.width);
        let bottom = u64::from(self.y) + u64::from(self.height);
        right <= u64::from(target.width) && bottom <= u64::from(target.height)
    }
}

/// Scaling policy selector for one source -> target pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScaleMode {
    /// Fill the whole target raster (may distort aspect ratio).
    Stretched,
    /// No scaling: source-size viewport centered in target.
    Centered,
    /// Largest aspect-true integer-dimension rectangle inside target.
    AspectFit,
    /// Largest integer multiple of source that fits, centered.
    Integer,
}

/// Why viewport planning refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScaleError {
    /// Source width or height is zero.
    InvalidSource,
    /// Target width or height is zero.
    InvalidTarget,
    /// Centered mode cannot place a source larger than the target.
    SourceExceedsTarget,
    /// Aspect-fit rounding collapsed a viewport dimension to zero.
    DegenerateViewport,
    /// Integer scale factor is below 1 (target smaller than source).
    IntegerFactorBelowOne,
    /// Intermediate pixel arithmetic overflowed.
    Overflow,
}

/// Planned viewport plus the scaling mode and integer factor (if any).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewportPlan {
    pub mode: ScaleMode,
    pub viewport: Viewport,
    /// `Some(factor)` only for [`ScaleMode::Integer`].
    pub integer_factor: Option<u32>,
}

fn validate_sizes(source: Size, target: Size) -> Result<(), ScaleError> {
    if source.width == 0 || source.height == 0 {
        return Err(ScaleError::InvalidSource);
    }
    if target.width == 0 || target.height == 0 {
        return Err(ScaleError::InvalidTarget);
    }
    Ok(())
}

fn centered_offsets(
    area: Size,
    viewport_width: u32,
    viewport_height: u32,
) -> Result<(u32, u32), ScaleError> {
    if viewport_width > area.width || viewport_height > area.height {
        return Err(ScaleError::Overflow);
    }
    Ok((
        (area.width - viewport_width) / 2,
        (area.height - viewport_height) / 2,
    ))
}

/// Stretched full-bleed viewport covering the entire target.
pub fn stretched(source: Size, target: Size) -> Result<Viewport, ScaleError> {
    validate_sizes(source, target)?;
    Ok(Viewport {
        x: 0,
        y: 0,
        width: target.width,
        height: target.height,
    })
}

/// Centered 1:1 viewport (no scaling). Refuses a source larger than the
/// target rather than clipping or producing negative offsets.
pub fn centered(source: Size, target: Size) -> Result<Viewport, ScaleError> {
    validate_sizes(source, target)?;
    if source.width > target.width || source.height > target.height {
        return Err(ScaleError::SourceExceedsTarget);
    }
    let (x, y) = centered_offsets(target, source.width, source.height)?;
    Ok(Viewport {
        x,
        y,
        width: source.width,
        height: source.height,
    })
}

/// Largest aspect-true rectangle fitting inside target, centered.
/// Dimension truncation is floor; if either rounded dimension is zero,
/// fail closed.
pub fn aspect_fit(source: Size, target: Size) -> Result<Viewport, ScaleError> {
    validate_sizes(source, target)?;
    let target_w = u64::from(target.width);
    let target_h = u64::from(target.height);
    let source_w = u64::from(source.width);
    let source_h = u64::from(source.height);
    let lhs = target_w.checked_mul(source_h).ok_or(ScaleError::Overflow)?;
    let rhs = target_h.checked_mul(source_w).ok_or(ScaleError::Overflow)?;
    let (width, height) = if lhs <= rhs {
        // Width-limited: keep full target width, floor matching height.
        let height = target_w.checked_mul(source_h).ok_or(ScaleError::Overflow)? / source_w;
        (target_w, height)
    } else {
        // Height-limited: keep full target height, floor matching width.
        let width = target_h.checked_mul(source_w).ok_or(ScaleError::Overflow)? / source_h;
        (width, target_h)
    };
    if width == 0 || height == 0 {
        return Err(ScaleError::DegenerateViewport);
    }
    let width = u32::try_from(width).map_err(|_| ScaleError::Overflow)?;
    let height = u32::try_from(height).map_err(|_| ScaleError::Overflow)?;
    let (x, y) = centered_offsets(target, width, height)?;
    Ok(Viewport {
        x,
        y,
        width,
        height,
    })
}

/// Integer scaling: factor = floor(min(target_w/source_w,
/// target_h/source_h)); viewport = source * factor centered in target.
/// Factor below 1 fails closed.
pub fn integer_scaled(source: Size, target: Size) -> Result<(Viewport, u32), ScaleError> {
    validate_sizes(source, target)?;
    let factor = (target.width / source.width).min(target.height / source.height);
    if factor == 0 {
        return Err(ScaleError::IntegerFactorBelowOne);
    }
    let width_u64 = u64::from(source.width)
        .checked_mul(u64::from(factor))
        .ok_or(ScaleError::Overflow)?;
    let height_u64 = u64::from(source.height)
        .checked_mul(u64::from(factor))
        .ok_or(ScaleError::Overflow)?;
    let width = u32::try_from(width_u64).map_err(|_| ScaleError::Overflow)?;
    let height = u32::try_from(height_u64).map_err(|_| ScaleError::Overflow)?;
    let (x, y) = centered_offsets(target, width, height)?;
    Ok((
        Viewport {
            x,
            y,
            width,
            height,
        },
        factor,
    ))
}

/// Plan a viewport for the requested scaling mode.
pub fn plan_viewport(
    mode: ScaleMode,
    source: Size,
    target: Size,
) -> Result<ViewportPlan, ScaleError> {
    validate_sizes(source, target)?;
    match mode {
        ScaleMode::Stretched => Ok(ViewportPlan {
            mode,
            viewport: stretched(source, target)?,
            integer_factor: None,
        }),
        ScaleMode::Centered => Ok(ViewportPlan {
            mode,
            viewport: centered(source, target)?,
            integer_factor: None,
        }),
        ScaleMode::AspectFit => Ok(ViewportPlan {
            mode,
            viewport: aspect_fit(source, target)?,
            integer_factor: None,
        }),
        ScaleMode::Integer => {
            let (viewport, factor) = integer_scaled(source, target)?;
            Ok(ViewportPlan {
                mode,
                viewport,
                integer_factor: Some(factor),
            })
        }
    }
}

#[cfg(test)]
#[path = "scaler_model/tests.rs"]
mod tests;
