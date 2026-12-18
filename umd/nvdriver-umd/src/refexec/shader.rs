use super::blend_depth::to_byte;
use super::raster::{edge, ShaderView, Vert};
use super::sampling::read_u32;
use super::state::{PsColor, StageBind, VARYINGS};
use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn link_shaders(
    mem: &mut ShaderMem<'_>,
    vs: &StageBind,
    ps: &StageBind,
    scratch: &[f32],
    count: u16,
    stride: u16,
    cb: [&[u8]; 4],
    instance_id: u32,
) -> Result<usize, ExecError> {
    let need = (count as usize).saturating_mul(VARYINGS);
    if mem.vs_out.len() < need {
        return Err(ExecError::ArenaTooSmall);
    }
    if vs.on {
        let bytes = blob_slice(mem.blob, vs)?;
        let info = crate::dxbc::decode_container(bytes, mem.code, mem.icb)
            .map_err(|_| ExecError::Shader)?;
        for slot in 0..count {
            run_vs(
                &mem.code[..info.instructions],
                scratch,
                stride,
                slot,
                mem.vs_out,
                vs.budget,
                cb,
                instance_id,
            )?;
        }
    } else {
        for slot in 0..count {
            store_attr(scratch, stride, slot, mem.vs_out);
        }
    }
    if ps.on {
        let bytes = blob_slice(mem.blob, ps)?;
        let info = crate::dxbc::decode_container(bytes, mem.code, mem.icb)
            .map_err(|_| ExecError::Shader)?;
        Ok(info.instructions)
    } else {
        Ok(0)
    }
}

pub(super) fn blob_slice<'a>(blob: &'a [u8], bind: &StageBind) -> Result<&'a [u8], ExecError> {
    let start = bind.off as usize;
    let end = start
        .checked_add(bind.len as usize)
        .ok_or(ExecError::Shader)?;
    blob.get(start..end).ok_or(ExecError::Shader)
}

pub(super) fn store_attr(scratch: &[f32], stride: u16, slot: u16, vs_out: &mut [[f32; 4]]) {
    let at = (slot as usize).saturating_mul(stride as usize);
    let mut position = [0f32, 0.0, 0.0, 1.0];
    position[0] = scratch.get(at).copied().unwrap_or(0.0);
    position[1] = scratch.get(at.saturating_add(1)).copied().unwrap_or(0.0);
    let mut uv = [0f32, 0.0, 0.0, 1.0];
    if stride >= 4 {
        uv[0] = scratch.get(at.saturating_add(2)).copied().unwrap_or(0.0);
        uv[1] = scratch.get(at.saturating_add(3)).copied().unwrap_or(0.0);
    }
    let base = (slot as usize).saturating_mul(VARYINGS);
    if let Some(row) = vs_out.get_mut(base) {
        *row = position;
    }
    if let Some(row) = vs_out.get_mut(base + 1) {
        *row = uv;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run_vs(
    code: &[crate::dxbc::Inst],
    scratch: &[f32],
    stride: u16,
    slot: u16,
    vs_out: &mut [[f32; 4]],
    budget: u32,
    cb: [&[u8]; 4],
    instance_id: u32,
) -> Result<(), ExecError> {
    let mut v = [[0f32; 4]; VARYINGS];
    let mut r = [[0f32; 4]; 8];
    let mut o = [[0f32; 4]; VARYINGS];
    let mut x = [[0f32; 4]; 4];
    let at = (slot as usize).saturating_mul(stride as usize);
    v[0][0] = scratch.get(at).copied().unwrap_or(0.0);
    v[0][1] = scratch.get(at.saturating_add(1)).copied().unwrap_or(0.0);
    v[0][3] = 1.0;
    if stride >= 4 {
        v[1][0] = scratch.get(at.saturating_add(2)).copied().unwrap_or(0.0);
        v[1][1] = scratch.get(at.saturating_add(3)).copied().unwrap_or(0.0);
        v[1][3] = 1.0;
    }
    v[2][0] = instance_id as f32;
    let mut files = crate::shader_vm::Files {
        r: &mut r,
        v: &mut v,
        o: &mut o,
        cb,
        icb: &[],
        x: &mut x,
    };
    let bind = crate::shader_vm::SampleBind::legacy(None, 0, 1);
    crate::shader_vm::run(code, &mut files, &bind, budget).map_err(|_| ExecError::Shader)?;
    let base = (slot as usize).saturating_mul(VARYINGS);
    for (reg, value) in o.iter().enumerate() {
        if let Some(row) = vs_out.get_mut(base + reg) {
            *row = *value;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn eval_ps(
    view: &ShaderView<'_>,
    a: Vert,
    b: Vert,
    c: Vert,
    px: f32,
    py: f32,
) -> Result<Option<PsColor>, ExecError> {
    let Some((w0, w1, w2)) = bary_w(a.xy, b.xy, c.xy, px, py) else {
        return Ok(None);
    };
    let row = |slot: u32, reg: usize| {
        view.vs_out
            .get(slot as usize * VARYINGS + reg)
            .copied()
            .unwrap_or([0.0; 4])
    };
    let aw = safe_inv(row(a.slot, 0)[3]);
    let bw = safe_inv(row(b.slot, 0)[3]);
    let cw = safe_inv(row(c.slot, 0)[3]);
    let mut v = [[0f32; 4]; VARYINGS];
    for (reg, dest) in v.iter_mut().enumerate() {
        let ar = row(a.slot, reg);
        let br = row(b.slot, reg);
        let cr = row(c.slot, reg);
        for (lane, component) in dest.iter_mut().enumerate() {
            *component = persp([w0, w1, w2], [ar[lane], br[lane], cr[lane]], [aw, bw, cw]);
        }
    }
    let mut r = [[0f32; 4]; 8];
    let mut o = [[0f32; 4]; VARYINGS];
    let mut x = [[0f32; 4]; 4];
    let mut files = crate::shader_vm::Files {
        r: &mut r,
        v: &mut v,
        o: &mut o,
        cb: view.cb,
        icb: view.icb,
        x: &mut x,
    };
    let sample_bind = crate::shader_vm::SampleBind {
        textures: view.textures,
        filters: view.filters,
        addresses: view.addresses,
        tex_bound: view.tex_on,
        samp_bound: view.samp_on,
        mip_bias: view.mip_bias,
        aniso: view.aniso,
        border: view.border,
        srgb: view.srgb,
        mips: view.mips,
        grad: [0.0; 4],
    };
    match crate::shader_vm::run(view.ps, &mut files, &sample_bind, view.budget) {
        Ok(crate::shader_vm::Stop::Discard) => Ok(None),
        Ok(crate::shader_vm::Stop::Return) => {
            let pack = |row: [f32; 4]| {
                [
                    to_byte(row[0]),
                    to_byte(row[1]),
                    to_byte(row[2]),
                    to_byte(row[3]),
                ]
            };
            Ok(Some((pack(o[0]), [pack(o[1]), pack(o[2]), pack(o[3])])))
        }
        Err(_) => Err(ExecError::Shader),
    }
}

pub(super) fn safe_inv(w: f32) -> f32 {
    if w.is_finite() && w.abs() > 1.0e-8 {
        1.0 / w
    } else {
        1.0
    }
}

pub(super) fn persp(w: [f32; 3], sample: [f32; 3], inv: [f32; 3]) -> f32 {
    let den = w[0] * inv[0] + w[1] * inv[1] + w[2] * inv[2];
    if !den.is_finite() || den == 0.0 {
        return 0.0;
    }
    (w[0] * inv[0] * sample[0] + w[1] * inv[1] * sample[1] + w[2] * inv[2] * sample[2]) / den
}

pub(super) fn bary_w(
    a: (f32, f32),
    b: (f32, f32),
    c: (f32, f32),
    px: f32,
    py: f32,
) -> Option<(f32, f32, f32)> {
    let area = edge(a, b, c.0, c.1);
    if !area.is_finite() || area == 0.0 {
        return None;
    }
    let w0 = edge(b, c, px, py) / area;
    let w1 = edge(c, a, px, py) / area;
    let w2 = edge(a, b, px, py) / area;
    if w0.is_finite() && w1.is_finite() && w2.is_finite() {
        Some((w0, w1, w2))
    } else {
        None
    }
}

pub(super) fn dispatch_cs(
    payload: &[u8],
    cs: &StageBind,
    shaders: Option<&mut ShaderMem<'_>>,
) -> Result<(), ExecError> {
    if payload.len() != 16 || !cs.on {
        return Err(if payload.len() != 16 {
            ExecError::Stream(StreamError::Corrupt)
        } else {
            ExecError::Shader
        });
    }
    let groups = [
        read_u32(payload, 0),
        read_u32(payload, 4),
        read_u32(payload, 8),
    ];
    let stride = read_u32(payload, 12);
    if stride != 0 && (stride > 1024 || !stride.is_multiple_of(4)) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let group_n = (groups[0] as u64)
        .checked_mul(groups[1] as u64)
        .and_then(|n| n.checked_mul(groups[2] as u64))
        .ok_or(ExecError::Shader)?;
    if group_n > 64 {
        return Err(ExecError::Shader);
    }
    let Some(mem) = shaders else {
        return Err(ExecError::Shader);
    };
    let bytes = blob_slice(mem.blob, cs)?;
    let info =
        crate::dxbc::decode_container(bytes, mem.code, mem.icb).map_err(|_| ExecError::Shader)?;
    let dims = thread_dims(&mem.code[..info.instructions])?;
    let thread_n = (dims[0] as u64)
        .checked_mul(dims[1] as u64)
        .and_then(|n| n.checked_mul(dims[2] as u64))
        .ok_or(ExecError::Shader)?;
    if group_n.saturating_mul(thread_n) > 64 {
        return Err(ExecError::Shader);
    }
    let program = info.instructions;
    for gz in 0..groups[2] {
        for gy in 0..groups[1] {
            for gx in 0..groups[0] {
                for lz in 0..dims[2] {
                    for ly in 0..dims[1] {
                        for lx in 0..dims[0] {
                            crate::shader_vm::run_cs(
                                &mem.code[..program],
                                cs.budget,
                                mem.uav,
                                stride,
                                [lx, ly, lz],
                                [gx, gy, gz],
                            )
                            .map_err(|_| ExecError::Shader)?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn thread_dims(code: &[crate::dxbc::Inst]) -> Result<[u32; 3], ExecError> {
    let mut dims = None;
    for inst in code {
        if inst.op == crate::dxbc::OP_DCL_THREAD_GROUP {
            dims = Some([inst.dst.index0, inst.dst.index1, inst.aux]);
        }
    }
    let dims = dims.ok_or(ExecError::Shader)?;
    if dims.contains(&0) {
        return Err(ExecError::Shader);
    }
    let product = (dims[0] as u64)
        .checked_mul(dims[1] as u64)
        .and_then(|n| n.checked_mul(dims[2] as u64))
        .ok_or(ExecError::Shader)?;
    if product > 64 {
        Err(ExecError::Shader)
    } else {
        Ok(dims)
    }
}
