//! DXBC container and shader-model 4/5 token decoder.
//!
//! Bit positions follow the public section names in
//! `d3d11TokenizedProgramFormat.hpp` (Version Token, Opcode Format,
//! Instruction Operand Format, Extended Instruction Operand Format,
//! Custom-Data Block, Resource Declaration, Temp Register Declaration).
//! Numeric opcode values were checked against that header's enumerator
//! order and against the winapi binding of the same header. This file
//! does not reproduce the header's tables. **NOT-GPU-VERIFIED.**

#[cfg(test)]
pub mod asm;
#[cfg(test)]
mod tests;

pub const OP_ADD: u16 = 0;
pub const OP_AND: u16 = 1;
pub const OP_BREAK: u16 = 2;
pub const OP_BREAKC: u16 = 3;
pub const OP_DISCARD: u16 = 13;
pub const OP_DIV: u16 = 14;
pub const OP_DP2: u16 = 15;
pub const OP_DP3: u16 = 16;
pub const OP_DP4: u16 = 17;
pub const OP_ELSE: u16 = 18;
pub const OP_ENDIF: u16 = 21;
pub const OP_ENDLOOP: u16 = 22;
pub const OP_EQ: u16 = 24;
pub const OP_EXP: u16 = 25;
pub const OP_FRC: u16 = 26;
pub const OP_FTOI: u16 = 27;
pub const OP_FTOU: u16 = 28;
pub const OP_GE: u16 = 29;
pub const OP_IADD: u16 = 30;
pub const OP_IF: u16 = 31;
pub const OP_IEQ: u16 = 32;
pub const OP_INE: u16 = 39;
pub const OP_IGE: u16 = 33;
pub const OP_ILT: u16 = 34;
pub const OP_IMUL: u16 = 38;
pub const OP_ISHL: u16 = 41;
pub const OP_ISHR: u16 = 42;
pub const OP_ITOF: u16 = 43;
pub const OP_LD: u16 = 45;
pub const OP_LOG: u16 = 47;
pub const OP_LOOP: u16 = 48;
pub const OP_LT: u16 = 49;
pub const OP_MAD: u16 = 50;
pub const OP_MIN: u16 = 51;
pub const OP_MAX: u16 = 52;
pub const OP_CUSTOMDATA: u16 = 53;
pub const OP_MOV: u16 = 54;
pub const OP_MOVC: u16 = 55;
pub const OP_MUL: u16 = 56;
pub const OP_NE: u16 = 57;
pub const OP_NOP: u16 = 58;
pub const OP_NOT: u16 = 59;
pub const OP_OR: u16 = 60;
pub const OP_RESINFO: u16 = 61;
pub const OP_RET: u16 = 62;
pub const OP_ROUND_NE: u16 = 64;
pub const OP_ROUND_NI: u16 = 65;
pub const OP_ROUND_PI: u16 = 66;
pub const OP_ROUND_Z: u16 = 67;
pub const OP_RSQ: u16 = 68;
pub const OP_SAMPLE: u16 = 69;
pub const OP_SAMPLE_L: u16 = 72;
pub const OP_SAMPLE_B: u16 = 74;
pub const OP_SQRT: u16 = 75;
pub const OP_SINCOS: u16 = 77;
pub const OP_ULT: u16 = 79;
pub const OP_UGE: u16 = 80;
pub const OP_USHR: u16 = 85;
pub const OP_UTOF: u16 = 86;
pub const OP_XOR: u16 = 87;
pub const OP_DCL_RESOURCE: u16 = 88;
pub const OP_DCL_CONSTANT_BUFFER: u16 = 89;
pub const OP_DCL_SAMPLER: u16 = 90;
pub const OP_DCL_INPUT: u16 = 95;
pub const OP_DCL_INPUT_SGV: u16 = 96;
pub const OP_DCL_INPUT_SIV: u16 = 97;
pub const OP_DCL_INPUT_PS: u16 = 98;
pub const OP_DCL_OUTPUT: u16 = 101;
pub const OP_DCL_TEMPS: u16 = 104;
pub const OP_DCL_INDEXABLE_TEMP: u16 = 105;
pub const OP_DCL_GLOBAL_FLAGS: u16 = 106;
pub const OP_RCP: u16 = 129;
/// `D3D11_SB_OPCODE_DCL_THREAD_GROUP` in the public tokenized-format enumerator.
pub const OP_DCL_THREAD_GROUP: u16 = 155;
pub const OP_LD_RAW: u16 = 165;
pub const OP_STORE_RAW: u16 = 166;
pub const OP_LD_STRUCTURED: u16 = 167;
pub const OP_STORE_STRUCTURED: u16 = 168;
pub const OP_ATOMIC_AND: u16 = 169;
pub const OP_ATOMIC_OR: u16 = 170;
pub const OP_ATOMIC_XOR: u16 = 171;
pub const OP_ATOMIC_IADD: u16 = 173;
pub const OP_ATOMIC_UMAX: u16 = 176;
pub const OP_ATOMIC_UMIN: u16 = 177;
pub const OP_IMM_ATOMIC_IADD: u16 = 180;
pub const OP_SYNC: u16 = 190;
pub const KIND_UAV: u8 = 30;

pub const KIND_TEMP: u8 = 0;
pub const KIND_INPUT: u8 = 1;
pub const KIND_OUTPUT: u8 = 2;
pub const KIND_INDEXABLE: u8 = 3;
pub const KIND_IMM32: u8 = 4;
pub const KIND_SAMPLER: u8 = 6;
pub const KIND_RESOURCE: u8 = 7;
pub const KIND_CB: u8 = 8;
pub const KIND_ICB: u8 = 9;
pub const KIND_NULL: u8 = 13;

const MAX_CHUNKS: usize = 12;
const ICB_CLASS: u32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DxbcError {
    Truncated,
    BadMagic,
    Overflow,
    BadVersion,
    BadOperand,
    Full,
    Limit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Ps = 0,
    Vs = 1,
    Gs = 2,
    Hs = 3,
    Ds = 4,
    Cs = 5,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShaderInfo {
    pub stage: Stage,
    pub major: u8,
    pub minor: u8,
    pub instructions: usize,
    pub icb_vecs: usize,
}

#[derive(Clone, Copy, Debug)]
pub struct Operand {
    pub kind: u8,
    pub mask: u8,
    pub swizzle: u8,
    pub modifier: u8,
    pub index0: u32,
    pub index1: u32,
    pub imm: [u32; 4],
    pub flags: u8,
}

impl Default for Operand {
    fn default() -> Self {
        Self {
            kind: KIND_NULL,
            mask: 0,
            swizzle: 0xe4,
            modifier: 0,
            index0: 0,
            index1: 0,
            imm: [0; 4],
            flags: 0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Inst {
    pub op: u16,
    pub saturate: bool,
    pub test_nz: bool,
    pub aux: u32,
    pub dst: Operand,
    pub dst_lo: Operand,
    pub src: [Operand; 4],
    pub src_n: u8,
}

impl Default for Inst {
    fn default() -> Self {
        Self {
            op: OP_NOP,
            saturate: false,
            test_nz: false,
            aux: 0,
            dst: Operand::default(),
            dst_lo: Operand::default(),
            src: [Operand::default(); 4],
            src_n: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub fourcc: [u8; 4],
    pub data_off: usize,
    pub data_len: usize,
}

/// Walk a DXBC container. The 16-byte digest at offset 4 is not checked.
/// Public notes describe that digest as MD5 of the container with those
/// bytes cleared.
pub fn parse_container(bytes: &[u8]) -> Result<(ShaderInfoMeta, Chunk), DxbcError> {
    if bytes.len() < 32 {
        return Err(DxbcError::Truncated);
    }
    if bytes.get(..4) != Some(b"DXBC") {
        return Err(DxbcError::BadMagic);
    }
    let total = read_u32(bytes, 24)? as usize;
    if total < 32 || total > bytes.len() {
        return Err(DxbcError::Truncated);
    }
    let count = read_u32(bytes, 28)? as usize;
    if count > MAX_CHUNKS {
        return Err(DxbcError::Limit);
    }
    let table = 32usize
        .checked_add(count.checked_mul(4).ok_or(DxbcError::Overflow)?)
        .ok_or(DxbcError::Overflow)?;
    if table > total {
        return Err(DxbcError::Overflow);
    }
    let mut shader: Option<Chunk> = None;
    let mut meta = ShaderInfoMeta::default();
    for index in 0..count {
        let at = 32 + index * 4;
        let offset = read_u32(bytes, at)? as usize;
        if offset.checked_add(8).map(|end| end > total).unwrap_or(true) {
            return Err(DxbcError::Overflow);
        }
        let fourcc = [
            *bytes.get(offset).ok_or(DxbcError::Truncated)?,
            *bytes.get(offset + 1).ok_or(DxbcError::Truncated)?,
            *bytes.get(offset + 2).ok_or(DxbcError::Truncated)?,
            *bytes.get(offset + 3).ok_or(DxbcError::Truncated)?,
        ];
        let data_len = read_u32(bytes, offset + 4)? as usize;
        let data_off = offset + 8;
        if data_off
            .checked_add(data_len)
            .map(|end| end > total)
            .unwrap_or(true)
        {
            return Err(DxbcError::Overflow);
        }
        note_fourcc(&mut meta, &fourcc);
        if fourcc == *b"SHEX" || (fourcc == *b"SHDR" && shader.is_none()) {
            shader = Some(Chunk {
                fourcc,
                data_off,
                data_len,
            });
        }
    }
    let chunk = shader.ok_or(DxbcError::Truncated)?;
    Ok((meta, chunk))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderInfoMeta {
    pub shdr: bool,
    pub shex: bool,
    pub isgn: bool,
    pub osgn: bool,
    pub osg5: bool,
    pub pcsg: bool,
    pub rdef: bool,
    pub stat: bool,
    pub sfi0: bool,
}

fn note_fourcc(meta: &mut ShaderInfoMeta, fourcc: &[u8; 4]) {
    match fourcc {
        b"SHDR" => meta.shdr = true,
        b"SHEX" => meta.shex = true,
        b"ISGN" => meta.isgn = true,
        b"OSGN" => meta.osgn = true,
        b"OSG5" => meta.osg5 = true,
        b"PCSG" => meta.pcsg = true,
        b"RDEF" => meta.rdef = true,
        b"STAT" => meta.stat = true,
        b"SFI0" => meta.sfi0 = true,
        _ => {}
    }
}

pub fn decode_container(
    bytes: &[u8],
    out: &mut [Inst],
    icb: &mut [[u32; 4]],
) -> Result<ShaderInfo, DxbcError> {
    let (_meta, chunk) = parse_container(bytes)?;
    let data = bytes
        .get(chunk.data_off..chunk.data_off + chunk.data_len)
        .ok_or(DxbcError::Truncated)?;
    decode_shader(data, out, icb)
}

pub fn decode_shader(
    data: &[u8],
    out: &mut [Inst],
    icb: &mut [[u32; 4]],
) -> Result<ShaderInfo, DxbcError> {
    if data.len() < 8 || !data.len().is_multiple_of(4) {
        return Err(DxbcError::Truncated);
    }
    let n = data.len() / 4;
    if n > 256 {
        return Err(DxbcError::Limit);
    }
    decode_words(data, n, out, icb)
}

fn decode_words(
    data: &[u8],
    words: usize,
    out: &mut [Inst],
    icb: &mut [[u32; 4]],
) -> Result<ShaderInfo, DxbcError> {
    if words < 2 {
        return Err(DxbcError::Truncated);
    }
    let version = dword(data, 0)?;
    let minor = (version & 0xf) as u8;
    let major = ((version >> 4) & 0xf) as u8;
    let stage = match (version >> 16) & 0xffff {
        0 => Stage::Ps,
        1 => Stage::Vs,
        2 => Stage::Gs,
        3 => Stage::Hs,
        4 => Stage::Ds,
        5 => Stage::Cs,
        _ => return Err(DxbcError::BadVersion),
    };
    if !matches!((major, minor), (4, 0 | 1) | (5, 0)) {
        return Err(DxbcError::BadVersion);
    }
    let length = dword(data, 1)? as usize;
    if length < 2 || length > words {
        return Err(DxbcError::Truncated);
    }
    let mut cur = 2usize;
    let mut written = 0usize;
    let mut icb_vecs = 0usize;
    while cur < length {
        let start = cur;
        let token = dword(data, cur)?;
        cur += 1;
        let opcode = (token & 0x7ff) as u16;
        if opcode == OP_CUSTOMDATA {
            let class = token >> 11;
            let block = dword(data, cur)? as usize;
            if block < 2
                || start
                    .checked_add(block)
                    .map(|end| end > length)
                    .unwrap_or(true)
            {
                return Err(DxbcError::Overflow);
            }
            if class == ICB_CLASS {
                let body = block - 2;
                if !body.is_multiple_of(4) {
                    return Err(DxbcError::BadOperand);
                }
                let vecs = body / 4;
                if icb_vecs + vecs > icb.len() {
                    return Err(DxbcError::Full);
                }
                for vec in 0..vecs {
                    let base = cur + 1 + vec * 4;
                    let slot = icb.get_mut(icb_vecs + vec).ok_or(DxbcError::Full)?;
                    for (lane, dest) in slot.iter_mut().enumerate() {
                        *dest = dword(data, base + lane)?;
                    }
                }
                icb_vecs += vecs;
            }
            cur = start + block;
            continue;
        }
        let ilen = ((token >> 24) & 0x7f) as usize;
        if ilen == 0
            || start
                .checked_add(ilen)
                .map(|end| end > length)
                .unwrap_or(true)
        {
            return Err(DxbcError::Overflow);
        }
        let end = start + ilen;
        let mut ext = token;
        let mut chain = 0u8;
        let mut sample_off = 0u32;
        while ext & 0x8000_0000 != 0 {
            ext = dword(data, cur)?;
            cur += 1;
            chain = chain.saturating_add(1);
            if chain > 4 {
                return Err(DxbcError::Limit);
            }
            if ext & 0x3f == 1 {
                sample_off = ext;
            }
            if cur > end {
                return Err(DxbcError::Overflow);
            }
        }
        let mut inst = Inst {
            op: opcode,
            saturate: token & 0x0000_2000 != 0,
            test_nz: ((token >> 18) & 1) == 1,
            aux: sample_off,
            ..Inst::default()
        };
        match shape(opcode) {
            Shape::Skip => {}
            Shape::Temps => {
                inst.aux = dword(data, cur)?;
                cur += 1;
            }
            Shape::Indexable => {
                if cur + 3 > end {
                    return Err(DxbcError::Truncated);
                }
                inst.dst.index0 = dword(data, cur)?;
                inst.aux = dword(data, cur + 1)?;
                inst.dst.index1 = dword(data, cur + 2)?;
                cur += 3;
            }
            Shape::Dims3 => {
                if cur + 3 > end {
                    return Err(DxbcError::Truncated);
                }
                inst.dst.index0 = dword(data, cur)?;
                inst.dst.index1 = dword(data, cur + 1)?;
                inst.aux = dword(data, cur + 2)?;
                cur += 3;
            }
            Shape::Ops { dests, srcs } => {
                if dests >= 1 {
                    inst.dst = parse_operand(data, &mut cur, end, 0)?;
                }
                if dests >= 2 {
                    inst.dst_lo = parse_operand(data, &mut cur, end, 0)?;
                }
                let n = srcs.min(4);
                for index in 0..n {
                    inst.src[index as usize] = parse_operand(data, &mut cur, end, 0)?;
                }
                inst.src_n = n;
            }
        }
        if cur > end {
            return Err(DxbcError::Overflow);
        }
        cur = end;
        if opcode == OP_DCL_GLOBAL_FLAGS {
            inst.aux = (token >> 11) & 0x1fff;
        }
        if opcode == OP_DCL_RESOURCE {
            inst.aux = (token >> 11) & 0x1f;
        }
        if opcode == OP_DCL_INPUT_PS || opcode == OP_SYNC {
            inst.aux = (token >> 11) & 0xf;
        }
        let slot = out.get_mut(written).ok_or(DxbcError::Full)?;
        *slot = inst;
        written += 1;
    }
    Ok(ShaderInfo {
        stage,
        major,
        minor,
        instructions: written,
        icb_vecs,
    })
}

enum Shape {
    Skip,
    Temps,
    Indexable,
    Dims3,
    Ops { dests: u8, srcs: u8 },
}

fn shape(op: u16) -> Shape {
    match op {
        OP_DCL_TEMPS => Shape::Temps,
        OP_DCL_INDEXABLE_TEMP => Shape::Indexable,
        OP_DCL_THREAD_GROUP => Shape::Dims3,
        OP_RET | OP_NOP | OP_LOOP | OP_ENDLOOP | OP_ELSE | OP_ENDIF | OP_BREAK | OP_SYNC
        | OP_DCL_GLOBAL_FLAGS => Shape::Ops { dests: 0, srcs: 0 },
        OP_DISCARD | OP_IF | OP_BREAKC => Shape::Ops { dests: 0, srcs: 1 },
        OP_MOV | OP_SQRT | OP_RSQ | OP_RCP | OP_EXP | OP_LOG | OP_FRC | OP_ROUND_NE
        | OP_ROUND_NI | OP_ROUND_PI | OP_ROUND_Z | OP_FTOI | OP_FTOU | OP_ITOF | OP_UTOF
        | OP_NOT => Shape::Ops { dests: 1, srcs: 1 },
        OP_ADD | OP_MUL | OP_MIN | OP_MAX | OP_DP2 | OP_DP3 | OP_DP4 | OP_DIV | OP_IADD
        | OP_AND | OP_OR | OP_XOR | OP_EQ | OP_NE | OP_LT | OP_GE | OP_IEQ | OP_INE | OP_ILT
        | OP_IGE | OP_ULT | OP_UGE | OP_ISHL | OP_ISHR | OP_USHR => {
            Shape::Ops { dests: 1, srcs: 2 }
        }
        OP_MAD | OP_MOVC => Shape::Ops { dests: 1, srcs: 3 },
        OP_IMUL => Shape::Ops { dests: 2, srcs: 2 },
        OP_SINCOS => Shape::Ops { dests: 2, srcs: 1 },
        OP_LD | OP_RESINFO | OP_LD_RAW | OP_STORE_RAW | OP_ATOMIC_AND | OP_ATOMIC_OR
        | OP_ATOMIC_XOR | OP_ATOMIC_IADD | OP_ATOMIC_UMAX | OP_ATOMIC_UMIN => {
            Shape::Ops { dests: 1, srcs: 2 }
        }
        OP_LD_STRUCTURED | OP_STORE_STRUCTURED | OP_IMM_ATOMIC_IADD => {
            Shape::Ops { dests: 1, srcs: 3 }
        }
        OP_SAMPLE => Shape::Ops { dests: 1, srcs: 3 },
        OP_SAMPLE_L | OP_SAMPLE_B => Shape::Ops { dests: 1, srcs: 4 },
        OP_DCL_INPUT
        | OP_DCL_OUTPUT
        | OP_DCL_INPUT_SGV
        | OP_DCL_INPUT_SIV
        | OP_DCL_INPUT_PS
        | OP_DCL_SAMPLER
        | OP_DCL_RESOURCE
        | OP_DCL_CONSTANT_BUFFER => Shape::Ops { dests: 1, srcs: 0 },
        _ => Shape::Skip,
    }
}

fn parse_operand(
    data: &[u8],
    cur: &mut usize,
    end: usize,
    depth: u8,
) -> Result<Operand, DxbcError> {
    if depth > 3 {
        return Err(DxbcError::Limit);
    }
    if *cur >= end {
        return Err(DxbcError::Truncated);
    }
    let token = dword(data, *cur)?;
    *cur += 1;
    let mut op = Operand::default();
    let comp_code = token & 0x3;
    op.kind = ((token >> 12) & 0xff) as u8;
    let dim = ((token >> 20) & 0x3) as u8;
    let mut ext = token;
    let mut chain = 0u8;
    while ext & 0x8000_0000 != 0 {
        if *cur >= end {
            return Err(DxbcError::Truncated);
        }
        ext = dword(data, *cur)?;
        *cur += 1;
        chain = chain.saturating_add(1);
        if chain > 4 {
            return Err(DxbcError::Limit);
        }
        if ext & 0x3f == 1 {
            op.modifier = ((ext >> 6) & 0xff) as u8;
        }
    }
    op.mask = 0xf;
    match comp_code {
        0 => {
            op.mask = 0;
        }
        1 => {
            op.mask = 0x1;
        }
        2 => {
            let mode = (token >> 2) & 0x3;
            match mode {
                0 => op.mask = ((token >> 4) & 0xf) as u8,
                1 => op.swizzle = ((token >> 4) & 0xff) as u8,
                2 => {
                    let lane = ((token >> 4) & 0x3) as u8;
                    op.swizzle = lane | (lane << 2) | (lane << 4) | (lane << 6);
                    op.mask = 1 << lane;
                }
                _ => return Err(DxbcError::BadOperand),
            }
        }
        _ => return Err(DxbcError::BadOperand),
    }
    if dim > 3 {
        return Err(DxbcError::BadOperand);
    }
    for index in 0..dim {
        // The operand section describes 3-bit index fields. The published
        // mask macro names only two of those bits; values 0 through 3 match
        // both. Value 4 is taken from the bit-range comment.
        let repr = (token >> (22 + 3 * index)) & 0x7;
        match repr {
            0 => {
                let value = take(data, cur, end)?;
                if index == 0 {
                    op.index0 = value;
                } else if index == 1 {
                    op.index1 = value;
                }
            }
            1 => {
                let _hi = take(data, cur, end)?;
                let _lo = take(data, cur, end)?;
                op.flags |= 1;
            }
            2 => {
                let _rel = parse_operand(data, cur, end, depth + 1)?;
                op.flags |= 2;
            }
            3 => {
                let value = take(data, cur, end)?;
                if index == 0 {
                    op.index0 = value;
                } else if index == 1 {
                    op.index1 = value;
                }
                let _rel = parse_operand(data, cur, end, depth + 1)?;
                op.flags |= 2;
            }
            4 => {
                let _hi = take(data, cur, end)?;
                let _lo = take(data, cur, end)?;
                let _rel = parse_operand(data, cur, end, depth + 1)?;
                op.flags |= 3;
            }
            _ => return Err(DxbcError::BadOperand),
        }
    }
    if op.kind == KIND_IMM32 {
        let n = match comp_code {
            1 => 1,
            2 => 4,
            _ => 0,
        };
        for dest in op.imm.iter_mut().take(n) {
            *dest = take(data, cur, end)?;
        }
    }
    Ok(op)
}

fn take(data: &[u8], cur: &mut usize, end: usize) -> Result<u32, DxbcError> {
    if *cur >= end {
        return Err(DxbcError::Truncated);
    }
    let value = dword(data, *cur)?;
    *cur += 1;
    Ok(value)
}

fn dword(data: &[u8], index: usize) -> Result<u32, DxbcError> {
    read_u32(data, index.checked_mul(4).ok_or(DxbcError::Overflow)?)
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, DxbcError> {
    let raw = bytes.get(at..at + 4).ok_or(DxbcError::Truncated)?;
    let mut buf = [0u8; 4];
    buf.copy_from_slice(raw);
    Ok(u32::from_le_bytes(buf))
}
