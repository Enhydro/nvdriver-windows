#![allow(clippy::needless_range_loop)]
//! Bounded software interpreter for a vs_4_0 / ps_4_0 ALU subset.
//!
//! Register files are caller-owned. Subnormal float inputs and results are
//! flushed to zero. NaN comparisons follow IEEE (ordered compares are false,
//! `ne` is true). `min`/`max` keep the non-NaN operand when only one is NaN.
//! Integer operations use the raw 32-bit patterns. Saturate applies to
//! floating results and maps NaN to 0. A relative index or an unknown opcode
//! returns an error. Loops stop when the instruction budget is spent.
//! **NOT-GPU-VERIFIED.**

#[cfg(test)]
mod tests;

use crate::dxbc::{
    Inst, Operand, KIND_CB, KIND_ICB, KIND_IMM32, KIND_INDEXABLE, KIND_INPUT, KIND_NULL,
    KIND_OUTPUT, KIND_TEMP, OP_ADD, OP_AND, OP_ATOMIC_AND, OP_ATOMIC_IADD, OP_ATOMIC_OR,
    OP_ATOMIC_UMAX, OP_ATOMIC_UMIN, OP_ATOMIC_XOR, OP_BREAK, OP_BREAKC, OP_DCL_THREAD_GROUP,
    OP_DISCARD, OP_DIV, OP_DP2, OP_DP3, OP_DP4, OP_ELSE, OP_ENDIF, OP_ENDLOOP, OP_EQ, OP_EXP,
    OP_FRC, OP_FTOI, OP_FTOU, OP_GE, OP_IADD, OP_IEQ, OP_IF, OP_IGE, OP_ILT, OP_IMM_ATOMIC_IADD,
    OP_IMUL, OP_INE, OP_ISHL, OP_ISHR, OP_ITOF, OP_LD, OP_LD_RAW, OP_LD_STRUCTURED, OP_LOG,
    OP_LOOP, OP_LT, OP_MAD, OP_MAX, OP_MIN, OP_MOV, OP_MOVC, OP_MUL, OP_NE, OP_NOP, OP_NOT, OP_OR,
    OP_RCP, OP_RESINFO, OP_RET, OP_ROUND_NE, OP_ROUND_NI, OP_ROUND_PI, OP_ROUND_Z, OP_RSQ,
    OP_SAMPLE, OP_SAMPLE_B, OP_SAMPLE_L, OP_SINCOS, OP_SQRT, OP_STORE_RAW, OP_STORE_STRUCTURED,
    OP_SYNC, OP_UGE, OP_ULT, OP_USHR, OP_UTOF, OP_XOR,
};
use crate::refexec::sample;
use crate::surface::Surface;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VmError {
    Budget,
    Unsupported,
    Bounds,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Return,
    Discard,
}

pub struct Files<'a> {
    pub r: &'a mut [[f32; 4]],
    pub v: &'a mut [[f32; 4]],
    pub o: &'a mut [[f32; 4]],
    /// Constant-buffer bytes, 16 bytes per vec4, slots `cb0` through `cb3`.
    pub cb: [&'a [u8]; 4],
    pub icb: &'a [[f32; 4]],
    pub x: &'a mut [[f32; 4]],
}

pub struct SampleBind<'a> {
    pub textures: [Option<&'a Surface<'a>>; 4],
    pub filters: [u8; 4],
    pub addresses: [u8; 4],
    pub tex_bound: [bool; 4],
    pub samp_bound: [bool; 4],
    pub mip_bias: [f32; 4],
    pub aniso: [u8; 4],
    pub border: [[u8; 4]; 4],
    pub srgb: [bool; 4],
    pub mips: [u8; 4],
    /// Texture-coordinate derivatives `du/dx, dv/dx, du/dy, dv/dy`. Zero keeps mip 0.
    pub grad: [f32; 4],
}

impl<'a> SampleBind<'a> {
    pub fn legacy(texture: Option<&'a Surface<'a>>, filter: u8, address: u8) -> Self {
        let mut textures = [None; 4];
        textures[0] = texture;
        Self {
            textures,
            filters: [filter; 4],
            addresses: [address; 4],
            tex_bound: [texture.is_some(), false, false, false],
            samp_bound: [true, false, false, false],
            mip_bias: [0.0; 4],
            aniso: [1; 4],
            border: [[0; 4]; 4],
            srgb: [false; 4],
            mips: [1; 4],
            grad: [0.0; 4],
        }
    }
}

pub fn run(
    code: &[Inst],
    files: &mut Files<'_>,
    sample_bind: &SampleBind<'_>,
    budget: u32,
) -> Result<Stop, VmError> {
    let mut budget = budget.min(4096);
    let mut pc = 0usize;
    while pc < code.len() {
        if budget == 0 {
            return Err(VmError::Budget);
        }
        budget -= 1;
        let inst = code[pc];
        if inst.dst.flags & 2 != 0
            || inst
                .src
                .iter()
                .take(inst.src_n as usize)
                .any(|src| src.flags & 2 != 0)
        {
            return Err(VmError::Unsupported);
        }
        match inst.op {
            OP_NOP | 95 | 96 | 97 | 98 | 101 | 88 | 89 | 90 | 104 | 105 | 106
            | OP_DCL_THREAD_GROUP => {}
            OP_MOV => unary(&inst, files, |v| v)?,
            OP_ADD => binary(&inst, files, |a, b| a + b)?,
            OP_MUL => binary(&inst, files, |a, b| a * b)?,
            OP_DIV | OP_RCP => {
                if inst.op == OP_RCP {
                    unary(&inst, files, recip)?;
                } else {
                    binary(&inst, files, |a, b| recip(b) * a)?;
                }
            }
            OP_MAD => mad(&inst, files)?,
            OP_DP2 => dot(&inst, files, 2)?,
            OP_DP3 => dot(&inst, files, 3)?,
            OP_DP4 => dot(&inst, files, 4)?,
            OP_MIN => binary(&inst, files, fmin)?,
            OP_MAX => binary(&inst, files, fmax)?,
            OP_SQRT => unary(&inst, files, |v| if v < 0.0 { f32::NAN } else { v.sqrt() })?,
            OP_EXP => unary(&inst, files, f32::exp2)?,
            OP_LOG => unary(&inst, files, log2_ftz)?,
            OP_SINCOS => sincos(&inst, files)?,
            OP_RSQ => unary(&inst, files, |v| {
                if v < 0.0 {
                    f32::NAN
                } else {
                    recip(v.sqrt())
                }
            })?,
            OP_FRC => unary(&inst, files, |v| v - v.floor())?,
            OP_ROUND_NI => unary(&inst, files, f32::floor)?,
            OP_ROUND_PI => unary(&inst, files, f32::ceil)?,
            OP_ROUND_Z => unary(&inst, files, f32::trunc)?,
            OP_ROUND_NE => unary(&inst, files, round_even)?,
            OP_FTOI => unary_bits(&inst, files, ftoi)?,
            OP_FTOU => unary_bits(&inst, files, ftou)?,
            OP_ITOF => cast_int(&inst, files, true)?,
            OP_UTOF => cast_int(&inst, files, false)?,
            OP_IADD => binary_bits(&inst, files, |a, b| a.wrapping_add(b))?,
            OP_IMUL => imul(&inst, files)?,
            OP_ISHL => binary_bits(&inst, files, |a, b| a.wrapping_shl(b & 31))?,
            OP_ISHR => binary_bits(&inst, files, |a, b| ((a as i32) >> (b & 31)) as u32)?,
            OP_USHR => binary_bits(&inst, files, |a, b| a >> (b & 31))?,
            OP_AND => binary_bits(&inst, files, |a, b| a & b)?,
            OP_OR => binary_bits(&inst, files, |a, b| a | b)?,
            OP_XOR => binary_bits(&inst, files, |a, b| a ^ b)?,
            OP_NOT => unary_bits(&inst, files, |a| !a)?,
            OP_EQ => cmp_f(&inst, files, |a, b| a == b)?,
            OP_NE => cmp_f(&inst, files, |a, b| a != b)?,
            OP_LT => cmp_f(&inst, files, |a, b| a < b)?,
            OP_GE => cmp_f(&inst, files, |a, b| a >= b)?,
            OP_IEQ => cmp_i(&inst, files, |a, b| a == b)?,
            OP_INE => cmp_i(&inst, files, |a, b| a != b)?,
            OP_ILT => cmp_i(&inst, files, |a, b| a < b)?,
            OP_IGE => cmp_i(&inst, files, |a, b| a >= b)?,
            OP_ULT => cmp_u(&inst, files, |a, b| a < b)?,
            OP_UGE => cmp_u(&inst, files, |a, b| a >= b)?,
            OP_MOVC => movc(&inst, files)?,
            OP_SAMPLE | OP_SAMPLE_L => sample_op(&inst, files, sample_bind)?,
            OP_SAMPLE_B => {
                let _bias = read_f(files, &inst.src[3], 0)?;
                sample_op(&inst, files, sample_bind)?;
            }
            OP_LD => load_op(&inst, files, sample_bind)?,
            OP_RESINFO => resinfo_op(&inst, files, sample_bind)?,
            OP_RET => return Ok(Stop::Return),
            OP_DISCARD => {
                if cond(&inst, files)? {
                    return Ok(Stop::Discard);
                }
            }
            OP_IF => {
                if !cond(&inst, files)? {
                    pc = skip_if(code, pc)?;
                    continue;
                }
            }
            OP_ELSE => {
                pc = skip_endif(code, pc)?;
                continue;
            }
            OP_ENDIF | OP_LOOP => {}
            OP_ENDLOOP => {
                pc = loop_back(code, pc)?;
                continue;
            }
            OP_BREAK => {
                pc = skip_loop(code, pc)?;
                continue;
            }
            OP_BREAKC => {
                if cond(&inst, files)? {
                    pc = skip_loop(code, pc)?;
                    continue;
                }
            }
            _ => return Err(VmError::Unsupported),
        }
        pc += 1;
    }
    Ok(Stop::Return)
}

/// One compute thread. `v0.xyz` and `v1.xyz` are the group-thread and group
/// ids as raw unsigned bits. UAV loads, stores, and the atomic subset share
/// `uav`. `stride` 0 selects raw byte addressing. A sync with a non-zero flag
/// is a sequencing point in this sequential interpreter. **NOT-GPU-VERIFIED.**
pub fn run_cs(
    code: &[Inst],
    budget: u32,
    uav: &mut [u8],
    stride: u32,
    local: [u32; 3],
    group: [u32; 3],
) -> Result<(), VmError> {
    let mut budget = budget.min(4096);
    let mut r = [[0f32; 4]; 8];
    let mut v = [[0f32; 4]; 8];
    let mut o = [[0f32; 4]; 8];
    let mut x = [[0f32; 4]; 4];
    for lane in 0..3 {
        v[0][lane] = f32::from_bits(local[lane]);
        v[1][lane] = f32::from_bits(group[lane]);
    }
    let mut files = Files {
        r: &mut r,
        v: &mut v,
        o: &mut o,
        cb: [&[], &[], &[], &[]],
        icb: &[],
        x: &mut x,
    };
    let mut pc = 0usize;
    while pc < code.len() {
        if budget == 0 {
            return Err(VmError::Budget);
        }
        budget -= 1;
        let inst = code[pc];
        if inst.dst.flags & 2 != 0
            || inst
                .src
                .iter()
                .take(inst.src_n as usize)
                .any(|src| src.flags & 2 != 0)
        {
            return Err(VmError::Unsupported);
        }
        match inst.op {
            OP_NOP | OP_DCL_THREAD_GROUP | 95 | 96 | 97 | 98 | 101 | 88 | 89 | 90 | 104 | 105
            | 106 => {}
            OP_RET => return Ok(()),
            OP_MOV => unary(&inst, &mut files, |value| value)?,
            OP_ISHL => binary_bits(&inst, &mut files, |a, b| a.wrapping_shl(b))?,
            OP_SYNC => {
                if inst.aux == 0 || inst.aux > 0xf {
                    return Err(VmError::Unsupported);
                }
            }
            OP_LD_RAW => {
                let addr = read_bits(&files, &inst.src[0], 0)?;
                ld_raw(&inst, &mut files, uav, addr)?;
            }
            OP_STORE_RAW => {
                let addr = read_bits(&files, &inst.src[0], 0)?;
                store_raw(&inst, &files, uav, addr)?;
            }
            OP_LD_STRUCTURED => {
                let base = structured_base(
                    read_bits(&files, &inst.src[0], 0)?,
                    read_bits(&files, &inst.src[1], 0)?,
                    stride,
                )?;
                ld_raw(&inst, &mut files, uav, base)?;
            }
            OP_STORE_STRUCTURED => {
                let base = structured_base(
                    read_bits(&files, &inst.src[0], 0)?,
                    read_bits(&files, &inst.src[1], 0)?,
                    stride,
                )?;
                store_value(&inst, &files, uav, base, &inst.src[2])?;
            }
            OP_ATOMIC_AND => atomic(&inst, &files, uav, |old, src| old & src)?,
            OP_ATOMIC_OR => atomic(&inst, &files, uav, |old, src| old | src)?,
            OP_ATOMIC_XOR => atomic(&inst, &files, uav, |old, src| old ^ src)?,
            OP_ATOMIC_IADD => atomic(&inst, &files, uav, |old, src| old.wrapping_add(src))?,
            OP_ATOMIC_UMAX => atomic(&inst, &files, uav, |old, src| old.max(src))?,
            OP_ATOMIC_UMIN => atomic(&inst, &files, uav, |old, src| old.min(src))?,
            OP_IMM_ATOMIC_IADD => imm_atomic_iadd(&inst, &mut files, uav)?,
            _ => return Err(VmError::Unsupported),
        }
        pc += 1;
    }
    Ok(())
}

fn structured_base(index: u32, byte_off: u32, stride: u32) -> Result<u32, VmError> {
    if stride == 0 || stride > 1024 || !stride.is_multiple_of(4) || byte_off >= stride {
        return Err(VmError::Unsupported);
    }
    index
        .checked_mul(stride)
        .and_then(|base| base.checked_add(byte_off))
        .ok_or(VmError::Bounds)
}

fn uav_index(addr: u32, lane: usize) -> Result<usize, VmError> {
    (addr as usize)
        .checked_add(lane.saturating_mul(4))
        .ok_or(VmError::Bounds)
}

fn load_u32(uav: &[u8], at: usize) -> Result<u32, VmError> {
    let raw = uav.get(at..at + 4).ok_or(VmError::Bounds)?;
    Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

fn store_u32(uav: &mut [u8], at: usize, value: u32) -> Result<(), VmError> {
    let slot = uav.get_mut(at..at + 4).ok_or(VmError::Bounds)?;
    slot.copy_from_slice(&value.to_le_bytes());
    Ok(())
}

fn ld_raw(inst: &Inst, files: &mut Files<'_>, uav: &[u8], addr: u32) -> Result<(), VmError> {
    let mut out = [0u32; 4];
    for lane in 0..4 {
        if inst.dst.mask & (1 << lane) == 0 {
            continue;
        }
        out[lane] = load_u32(uav, uav_index(addr, lane)?)?;
    }
    write_bits(files, &inst.dst, out)
}

fn store_raw(inst: &Inst, files: &Files<'_>, uav: &mut [u8], addr: u32) -> Result<(), VmError> {
    store_value(inst, files, uav, addr, &inst.src[1])
}

fn store_value(
    inst: &Inst,
    files: &Files<'_>,
    uav: &mut [u8],
    addr: u32,
    src: &crate::dxbc::Operand,
) -> Result<(), VmError> {
    for lane in 0..4 {
        if inst.dst.mask & (1 << lane) == 0 {
            continue;
        }
        let at = uav_index(addr, lane)?;
        if uav.get(at..at + 4).is_none() {
            return Err(VmError::Bounds);
        }
    }
    for lane in 0..4 {
        if inst.dst.mask & (1 << lane) == 0 {
            continue;
        }
        store_u32(uav, uav_index(addr, lane)?, read_bits(files, src, lane)?)?;
    }
    Ok(())
}

fn atomic(
    inst: &Inst,
    files: &Files<'_>,
    uav: &mut [u8],
    op: impl Fn(u32, u32) -> u32,
) -> Result<(), VmError> {
    let at = uav_index(read_bits(files, &inst.src[0], 0)?, 0)?;
    let old = load_u32(uav, at)?;
    let src = read_bits(files, &inst.src[1], 0)?;
    store_u32(uav, at, op(old, src))
}

fn imm_atomic_iadd(inst: &Inst, files: &mut Files<'_>, uav: &mut [u8]) -> Result<(), VmError> {
    let at = uav_index(read_bits(files, &inst.src[1], 0)?, 0)?;
    let old = load_u32(uav, at)?;
    let src = read_bits(files, &inst.src[2], 0)?;
    store_u32(uav, at, old.wrapping_add(src))?;
    write_bits(files, &inst.dst, [old; 4])
}

fn cast_int(inst: &Inst, files: &mut Files<'_>, signed: bool) -> Result<(), VmError> {
    let mut out = [0f32; 4];
    for lane in 0..4 {
        let bits = read_bits(files, &inst.src[0], lane)?;
        out[lane] = if signed {
            (bits as i32) as f32
        } else {
            bits as f32
        };
    }
    write_f(files, &inst.dst, out, inst.saturate)
}

fn unary(inst: &Inst, files: &mut Files<'_>, op: impl Fn(f32) -> f32) -> Result<(), VmError> {
    let mut out = [0f32; 4];
    for lane in 0..4 {
        out[lane] = ftz(op(read_f(files, &inst.src[0], lane)?));
    }
    write_f(files, &inst.dst, out, inst.saturate)
}

fn binary(inst: &Inst, files: &mut Files<'_>, op: impl Fn(f32, f32) -> f32) -> Result<(), VmError> {
    let mut out = [0f32; 4];
    for lane in 0..4 {
        let a = read_f(files, &inst.src[0], lane)?;
        let b = read_f(files, &inst.src[1], lane)?;
        out[lane] = ftz(op(a, b));
    }
    write_f(files, &inst.dst, out, inst.saturate)
}

fn mad(inst: &Inst, files: &mut Files<'_>) -> Result<(), VmError> {
    let mut out = [0f32; 4];
    for lane in 0..4 {
        let a = read_f(files, &inst.src[0], lane)?;
        let b = read_f(files, &inst.src[1], lane)?;
        let c = read_f(files, &inst.src[2], lane)?;
        out[lane] = ftz(a * b + c);
    }
    write_f(files, &inst.dst, out, inst.saturate)
}

fn dot(inst: &Inst, files: &mut Files<'_>, n: usize) -> Result<(), VmError> {
    let mut acc = 0f32;
    for lane in 0..n {
        acc += read_f(files, &inst.src[0], lane)? * read_f(files, &inst.src[1], lane)?;
    }
    let value = ftz(acc);
    write_f(files, &inst.dst, [value; 4], inst.saturate)
}

fn unary_bits(inst: &Inst, files: &mut Files<'_>, op: impl Fn(u32) -> u32) -> Result<(), VmError> {
    let mut out = [0u32; 4];
    for lane in 0..4 {
        out[lane] = op(read_bits(files, &inst.src[0], lane)?);
    }
    write_bits(files, &inst.dst, out)
}

fn binary_bits(
    inst: &Inst,
    files: &mut Files<'_>,
    op: impl Fn(u32, u32) -> u32,
) -> Result<(), VmError> {
    let mut out = [0u32; 4];
    for lane in 0..4 {
        out[lane] = op(
            read_bits(files, &inst.src[0], lane)?,
            read_bits(files, &inst.src[1], lane)?,
        );
    }
    write_bits(files, &inst.dst, out)
}

fn imul(inst: &Inst, files: &mut Files<'_>) -> Result<(), VmError> {
    let mut hi = [0u32; 4];
    let mut lo = [0u32; 4];
    for lane in 0..4 {
        let a = read_bits(files, &inst.src[0], lane)? as i32 as i64;
        let b = read_bits(files, &inst.src[1], lane)? as i32 as i64;
        let product = a.wrapping_mul(b) as u64;
        lo[lane] = product as u32;
        hi[lane] = (product >> 32) as u32;
    }
    write_bits(files, &inst.dst, hi)?;
    write_bits(files, &inst.dst_lo, lo)
}

fn cmp_f(inst: &Inst, files: &mut Files<'_>, op: impl Fn(f32, f32) -> bool) -> Result<(), VmError> {
    let mut out = [0u32; 4];
    for lane in 0..4 {
        let a = read_f(files, &inst.src[0], lane)?;
        let b = read_f(files, &inst.src[1], lane)?;
        out[lane] = if op(a, b) { 0xffff_ffff } else { 0 };
    }
    write_bits(files, &inst.dst, out)
}

fn cmp_i(inst: &Inst, files: &mut Files<'_>, op: impl Fn(i32, i32) -> bool) -> Result<(), VmError> {
    let mut out = [0u32; 4];
    for lane in 0..4 {
        let a = read_bits(files, &inst.src[0], lane)? as i32;
        let b = read_bits(files, &inst.src[1], lane)? as i32;
        out[lane] = if op(a, b) { 0xffff_ffff } else { 0 };
    }
    write_bits(files, &inst.dst, out)
}

fn cmp_u(inst: &Inst, files: &mut Files<'_>, op: impl Fn(u32, u32) -> bool) -> Result<(), VmError> {
    let mut out = [0u32; 4];
    for lane in 0..4 {
        let a = read_bits(files, &inst.src[0], lane)?;
        let b = read_bits(files, &inst.src[1], lane)?;
        out[lane] = if op(a, b) { 0xffff_ffff } else { 0 };
    }
    write_bits(files, &inst.dst, out)
}

fn movc(inst: &Inst, files: &mut Files<'_>) -> Result<(), VmError> {
    let mut out = [0u32; 4];
    for lane in 0..4 {
        let cond = read_bits(files, &inst.src[0], lane)?;
        let src = if cond != 0 {
            &inst.src[1]
        } else {
            &inst.src[2]
        };
        out[lane] = read_bits(files, src, lane)?;
    }
    write_bits(files, &inst.dst, out)
}

fn sincos(inst: &Inst, files: &mut Files<'_>) -> Result<(), VmError> {
    let mut sine = [0f32; 4];
    let mut cosine = [0f32; 4];
    for lane in 0..4 {
        let value = read_f(files, &inst.src[0], lane)?;
        sine[lane] = ftz(value.sin());
        cosine[lane] = ftz(value.cos());
    }
    write_f(files, &inst.dst, sine, inst.saturate)?;
    write_f(files, &inst.dst_lo, cosine, inst.saturate)
}

fn log2_ftz(value: f32) -> f32 {
    if value < 0.0 {
        f32::NAN
    } else if value == 0.0 {
        f32::NEG_INFINITY
    } else {
        value.log2()
    }
}

fn resource_slot(op: &Operand) -> Result<usize, VmError> {
    let slot = op.index0 as usize;
    if slot >= 4 {
        Err(VmError::Bounds)
    } else {
        Ok(slot)
    }
}

fn sample_op(inst: &Inst, files: &mut Files<'_>, bind: &SampleBind<'_>) -> Result<(), VmError> {
    let u = read_f(files, &inst.src[0], 0)?;
    let v = read_f(files, &inst.src[0], 1)?;
    let texture = resource_slot(&inst.src[1])?;
    let sampler = resource_slot(&inst.src[2])?;
    if !bind.tex_bound[texture] || !bind.samp_bound[sampler] {
        return Err(VmError::Bounds);
    }
    let Some(tex) = bind.textures[texture] else {
        return Err(VmError::Bounds);
    };
    let legacy = bind.mips[texture] <= 1
        && !bind.srgb[texture]
        && bind.aniso[sampler] <= 1
        && bind.filters[sampler] <= 1
        && bind.addresses[sampler] <= 2
        && bind.mip_bias[sampler] == 0.0
        && inst.op == OP_SAMPLE;
    let rgba = if legacy {
        let bytes = sample(tex, u, v, bind.filters[sampler], bind.addresses[sampler]);
        [
            f32::from(bytes[0]) / 255.0,
            f32::from(bytes[1]) / 255.0,
            f32::from(bytes[2]) / 255.0,
            f32::from(bytes[3]) / 255.0,
        ]
    } else {
        let explicit = if inst.op == OP_SAMPLE_L {
            Some(read_f(files, &inst.src[3], 0)?)
        } else {
            None
        };
        let extra = if inst.op == OP_SAMPLE_B {
            read_f(files, &inst.src[3], 0)?
        } else {
            0.0
        };
        crate::refexec::sample_ref(
            tex,
            crate::refexec::SampleQuery {
                u,
                v,
                dudx: bind.grad[0],
                dvdx: bind.grad[1],
                dudy: bind.grad[2],
                dvdy: bind.grad[3],
                filter: bind.filters[sampler],
                address: bind.addresses[sampler],
                bias: bind.mip_bias[sampler] + extra,
                explicit,
                aniso: bind.aniso[sampler],
                border: bind.border[sampler],
                srgb: bind.srgb[texture],
                mips: bind.mips[texture].max(1),
            },
        )
    };
    write_f(files, &inst.dst, rgba, inst.saturate)
}

fn resinfo_op(inst: &Inst, files: &mut Files<'_>, bind: &SampleBind<'_>) -> Result<(), VmError> {
    let mip = read_bits(files, &inst.src[0], 0)?;
    let texture = resource_slot(&inst.src[1])?;
    if !bind.tex_bound[texture] {
        return Err(VmError::Bounds);
    }
    let Some(tex) = bind.textures[texture] else {
        return Err(VmError::Bounds);
    };
    let levels = u32::from(bind.mips[texture].max(1));
    let (width, height) = if mip >= levels {
        (0, 0)
    } else {
        let mut w = tex.width;
        let mut h = tex.height;
        for _ in 0..mip {
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        (w, h)
    };
    write_bits(files, &inst.dst, [width, height, 1, levels])
}

fn load_op(inst: &Inst, files: &mut Files<'_>, bind: &SampleBind<'_>) -> Result<(), VmError> {
    let x = read_bits(files, &inst.src[0], 0)? as i32;
    let y = read_bits(files, &inst.src[0], 1)? as i32;
    let texture = resource_slot(&inst.src[1])?;
    if !bind.tex_bound[texture] {
        return Err(VmError::Bounds);
    }
    let Some(tex) = bind.textures[texture] else {
        return Err(VmError::Bounds);
    };
    let rgba = if x >= 0 && y >= 0 && (x as u32) < tex.width && (y as u32) < tex.height {
        crate::refexec::fetch(tex, x as u32, y as u32)
    } else {
        [0, 0, 0, 0]
    };
    let mut out = [0f32; 4];
    for lane in 0..4 {
        out[lane] = f32::from(rgba[lane]) / 255.0;
    }
    write_f(files, &inst.dst, out, inst.saturate)
}

fn cond(inst: &Inst, files: &mut Files<'_>) -> Result<bool, VmError> {
    let value = read_f(files, &inst.src[0], 0)?;
    let zero = value == 0.0;
    Ok(if inst.test_nz { !zero } else { zero })
}

fn skip_if(code: &[Inst], pc: usize) -> Result<usize, VmError> {
    let mut depth = 1i32;
    let mut index = pc + 1;
    while index < code.len() {
        match code[index].op {
            OP_IF => depth += 1,
            OP_ENDIF => {
                depth -= 1;
                if depth == 0 {
                    return Ok(index);
                }
            }
            OP_ELSE if depth == 1 => return Ok(index + 1),
            _ => {}
        }
        index += 1;
    }
    Err(VmError::Bounds)
}

fn skip_endif(code: &[Inst], pc: usize) -> Result<usize, VmError> {
    let mut depth = 1i32;
    let mut index = pc + 1;
    while index < code.len() {
        match code[index].op {
            OP_IF => depth += 1,
            OP_ENDIF => {
                depth -= 1;
                if depth == 0 {
                    return Ok(index);
                }
            }
            _ => {}
        }
        index += 1;
    }
    Err(VmError::Bounds)
}

fn skip_loop(code: &[Inst], pc: usize) -> Result<usize, VmError> {
    let mut depth = 1i32;
    let mut index = pc + 1;
    while index < code.len() {
        match code[index].op {
            OP_LOOP => depth += 1,
            OP_ENDLOOP => {
                depth -= 1;
                if depth == 0 {
                    return Ok(index + 1);
                }
            }
            _ => {}
        }
        index += 1;
    }
    Err(VmError::Bounds)
}

fn loop_back(code: &[Inst], pc: usize) -> Result<usize, VmError> {
    let mut depth = 1i32;
    let mut index = pc;
    while index > 0 {
        index -= 1;
        match code[index].op {
            OP_ENDLOOP => depth += 1,
            OP_LOOP => {
                depth -= 1;
                if depth == 0 {
                    return Ok(index + 1);
                }
            }
            _ => {}
        }
    }
    Err(VmError::Bounds)
}

fn read_f(files: &Files<'_>, op: &Operand, lane: usize) -> Result<f32, VmError> {
    Ok(ftz(modify(
        f32::from_bits(read_bits(files, op, lane)?),
        op.modifier,
    )))
}

fn read_bits(files: &Files<'_>, op: &Operand, lane: usize) -> Result<u32, VmError> {
    let src_lane = ((op.swizzle >> (2 * lane)) & 3) as usize;
    if op.kind == KIND_IMM32 {
        return Ok(*op.imm.get(src_lane).unwrap_or(&0));
    }
    if op.kind == KIND_NULL {
        return Ok(0);
    }
    if op.kind == KIND_CB {
        return cb_bits(files, op, src_lane);
    }
    let row = row(files, op)?;
    Ok(row.get(src_lane).copied().unwrap_or(0.0).to_bits())
}

fn cb_bits(files: &Files<'_>, op: &Operand, lane: usize) -> Result<u32, VmError> {
    let slot = op.index0 as usize;
    let bytes = files.cb.get(slot).copied().ok_or(VmError::Bounds)?;
    let at = (op.index1 as usize)
        .checked_mul(16)
        .and_then(|base| base.checked_add(lane.saturating_mul(4)))
        .ok_or(VmError::Bounds)?;
    let raw = bytes.get(at..at + 4).ok_or(VmError::Bounds)?;
    let mut buf = [0u8; 4];
    buf.copy_from_slice(raw);
    Ok(u32::from_le_bytes(buf))
}

fn row<'a>(files: &'a Files<'a>, op: &Operand) -> Result<&'a [f32; 4], VmError> {
    let index = op.index0 as usize;
    let table: &[[f32; 4]] = match op.kind {
        KIND_TEMP => files.r,
        KIND_INPUT => files.v,
        KIND_OUTPUT => files.o,
        KIND_INDEXABLE => files.x,
        KIND_ICB => return files.icb.get(index).ok_or(VmError::Bounds),
        _ => return Err(VmError::Unsupported),
    };
    table.get(index).ok_or(VmError::Bounds)
}

fn write_f(files: &mut Files<'_>, op: &Operand, value: [f32; 4], sat: bool) -> Result<(), VmError> {
    if op.kind == KIND_NULL {
        return Ok(());
    }
    let index = op.index0 as usize;
    let row = match op.kind {
        KIND_TEMP => files.r.get_mut(index),
        KIND_OUTPUT => files.o.get_mut(index),
        KIND_INDEXABLE => files.x.get_mut(index),
        KIND_INPUT => files.v.get_mut(index),
        _ => return Err(VmError::Unsupported),
    }
    .ok_or(VmError::Bounds)?;
    for lane in 0..4 {
        if op.mask & (1 << lane) == 0 {
            continue;
        }
        let mut component = value[lane];
        if sat {
            component = if component.is_nan() {
                0.0
            } else {
                component.clamp(0.0, 1.0)
            };
        }
        row[lane] = component;
    }
    Ok(())
}

fn write_bits(files: &mut Files<'_>, op: &Operand, value: [u32; 4]) -> Result<(), VmError> {
    let mut floats = [0f32; 4];
    for lane in 0..4 {
        floats[lane] = f32::from_bits(value[lane]);
    }
    write_f(files, op, floats, false)
}

fn modify(value: f32, modifier: u8) -> f32 {
    match modifier {
        1 => -value,
        2 => value.abs(),
        3 => -value.abs(),
        _ => value,
    }
}

fn ftz(value: f32) -> f32 {
    if value.is_nan() || value.is_infinite() {
        value
    } else if value.abs() < f32::MIN_POSITIVE {
        0.0
    } else {
        value
    }
}

fn fmin(a: f32, b: f32) -> f32 {
    if a.is_nan() {
        b
    } else if b.is_nan() {
        a
    } else {
        a.min(b)
    }
}

fn fmax(a: f32, b: f32) -> f32 {
    if a.is_nan() {
        b
    } else if b.is_nan() {
        a
    } else {
        a.max(b)
    }
}

fn recip(value: f32) -> f32 {
    if value == 0.0 {
        f32::INFINITY.copysign(value)
    } else {
        1.0 / value
    }
}

fn round_even(value: f32) -> f32 {
    let floor = value.floor();
    let frac = value - floor;
    let tie = (frac - 0.5).abs() <= f32::EPSILON;
    let odd = (floor as i32) & 1 != 0;
    if frac > 0.5 || (tie && odd) {
        floor + 1.0
    } else {
        floor
    }
}

fn ftoi(bits: u32) -> u32 {
    let value = f32::from_bits(bits);
    if !value.is_finite() {
        return 0;
    }
    if value >= i32::MAX as f32 {
        return i32::MAX as u32;
    }
    if value <= i32::MIN as f32 {
        return i32::MIN as u32;
    }
    value as i32 as u32
}

fn ftou(bits: u32) -> u32 {
    let value = f32::from_bits(bits);
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    if value >= u32::MAX as f32 {
        u32::MAX
    } else {
        value as u32
    }
}
