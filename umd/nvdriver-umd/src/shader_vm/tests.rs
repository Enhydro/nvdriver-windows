use super::{run, Files, SampleBind, Stop, VmError};
use crate::dxbc::asm::Prog;
use crate::dxbc::{
    decode_container, Inst, KIND_TEMP, OP_BREAKC, OP_ENDLOOP, OP_IADD, OP_IEQ, OP_LOOP, OP_MOV,
    OP_RET,
};

fn load(prog: &mut Prog) -> (Vec<Inst>, usize) {
    let mut blob = [0u8; 512];
    let n = prog.container(&mut blob);
    let mut code = [Inst::default(); 24];
    let mut icb = [[0u32; 4]; 2];
    let info = decode_container(&blob[..n], &mut code, &mut icb).unwrap();
    (code[..info.instructions].to_vec(), info.instructions)
}

fn run_code(code: &[Inst], budget: u32) -> Result<u32, VmError> {
    let mut r = [[0f32; 4]; 4];
    let mut v = [[0f32; 4]; 2];
    let mut o = [[0f32; 4]; 2];
    let mut x = [[0f32; 4]; 1];
    let mut files = Files {
        r: &mut r,
        v: &mut v,
        o: &mut o,
        cb: [&[], &[], &[], &[]],
        icb: &[],
        x: &mut x,
    };
    let bind = SampleBind::legacy(None, 0, 1);
    run(code, &mut files, &bind, budget)?;
    Ok(r[0][0].to_bits())
}

#[test]
fn iadd_and_break_stop_within_budget() {
    let mut prog = Prog::ps40();
    prog.dcl_temps(2);
    let start = prog.begin(OP_MOV as u32);
    prog.dst(KIND_TEMP as u32, 0);
    prog.imm_u([0, 0, 0, 0]);
    prog.end(start);
    let start = prog.begin(OP_LOOP as u32);
    prog.end(start);
    let start = prog.begin(OP_IADD as u32);
    prog.dst(KIND_TEMP as u32, 0);
    prog.src(KIND_TEMP as u32, 0);
    prog.imm_u([1, 0, 0, 0]);
    prog.end(start);
    let start = prog.begin(OP_IEQ as u32);
    prog.dst(KIND_TEMP as u32, 1);
    prog.src(KIND_TEMP as u32, 0);
    prog.imm_u([1, 0, 0, 0]);
    prog.end(start);
    let start = prog.begin_nz(OP_BREAKC as u32);
    prog.src(KIND_TEMP as u32, 1);
    prog.end(start);
    let start = prog.begin(OP_ENDLOOP as u32);
    prog.end(start);
    let start = prog.begin(OP_RET as u32);
    prog.end(start);
    let (owned, _) = load(&mut prog);
    assert_eq!(run_code(&owned, 32), Ok(1));
}

#[test]
fn endless_loop_returns_budget_error() {
    let mut prog = Prog::ps40();
    prog.dcl_temps(1);
    let start = prog.begin(OP_LOOP as u32);
    prog.end(start);
    let start = prog.begin(OP_IADD as u32);
    prog.dst(KIND_TEMP as u32, 0);
    prog.src(KIND_TEMP as u32, 0);
    prog.imm_u([1, 0, 0, 0]);
    prog.end(start);
    let start = prog.begin(OP_ENDLOOP as u32);
    prog.end(start);
    let (owned, _) = load(&mut prog);
    assert_eq!(run_code(&owned, 8), Err(VmError::Budget));
    let _ = Stop::Return;
}

#[test]
fn exp_log_sincos_and_cb_slot_are_bounded() {
    use crate::dxbc::{KIND_CB, KIND_OUTPUT, KIND_TEMP, OP_EXP, OP_LOG, OP_MOV, OP_RET, OP_SINCOS};
    let mut prog = Prog::ps40();
    prog.dcl_temps(1);
    prog.dcl_out(0);
    prog.dcl_out(1);
    let start = prog.begin(OP_EXP as u32);
    prog.dst(KIND_TEMP as u32, 0);
    prog.imm_f([1.0, 0.0, 0.0, 0.0]);
    prog.end(start);
    let start = prog.begin(OP_LOG as u32);
    prog.dst_mask(KIND_TEMP as u32, 0, 0x2);
    prog.imm_f([8.0, 8.0, 8.0, 8.0]);
    prog.end(start);
    let start = prog.begin(OP_SINCOS as u32);
    prog.dst_mask(KIND_OUTPUT as u32, 0, 0x1);
    prog.dst_mask(KIND_OUTPUT as u32, 1, 0x1);
    prog.imm_f([0.0, 0.0, 0.0, 0.0]);
    prog.end(start);
    let start = prog.begin(OP_MOV as u32);
    prog.dst_mask(KIND_OUTPUT as u32, 0, 0x1);
    prog.src_cb(2, 0);
    prog.end(start);
    let start = prog.begin(OP_RET as u32);
    prog.end(start);
    let (owned, _) = load(&mut prog);
    let mut r = [[0f32; 4]; 4];
    let mut v = [[0f32; 4]; 2];
    let mut o = [[0f32; 4]; 2];
    let mut x = [[0f32; 4]; 1];
    let cb2 = 3.5f32.to_le_bytes();
    let mut raw = [0u8; 16];
    raw[..4].copy_from_slice(&cb2);
    let mut files = Files {
        r: &mut r,
        v: &mut v,
        o: &mut o,
        cb: [&[], &[], &raw, &[]],
        icb: &[],
        x: &mut x,
    };
    let bind = SampleBind::legacy(None, 0, 1);
    run(&owned, &mut files, &bind, 32).unwrap();
    assert_eq!(r[0][0], 2.0);
    assert_eq!(r[0][1], 3.0);
    assert_eq!(o[1][0], 1.0);
    assert_eq!(o[0][0], 3.5);
    let mut bad = Prog::ps40();
    bad.dcl_temps(1);
    let start = bad.begin(OP_MOV as u32);
    bad.dst(KIND_TEMP as u32, 0);
    bad.push(2 | (1 << 2) | (0xe4 << 4) | ((KIND_CB as u32) << 12) | (2 << 20));
    bad.push(5);
    bad.push(0);
    bad.end(start);
    let (owned, _) = load(&mut bad);
    let mut r = [[0f32; 4]; 2];
    let mut v = [[0f32; 4]; 1];
    let mut o = [[0f32; 4]; 1];
    let mut x = [[0f32; 4]; 1];
    let mut files = Files {
        r: &mut r,
        v: &mut v,
        o: &mut o,
        cb: [&[], &[], &[], &[]],
        icb: &[],
        x: &mut x,
    };
    assert_eq!(run(&owned, &mut files, &bind, 8), Err(VmError::Bounds));
}

#[test]
fn output_and_input_past_v7_are_errors() {
    use crate::dxbc::{KIND_INPUT, KIND_OUTPUT, KIND_TEMP, OP_MOV, OP_RET};
    let mut prog = Prog::ps40();
    prog.dcl_temps(1);
    let start = prog.begin(OP_MOV as u32);
    prog.dst(KIND_OUTPUT as u32, 8);
    prog.imm_f([1.0, 0.0, 0.0, 1.0]);
    prog.end(start);
    let start = prog.begin(OP_RET as u32);
    prog.end(start);
    let (owned, _) = load(&mut prog);
    let mut r = [[0f32; 4]; 1];
    let mut v = [[0f32; 4]; 8];
    let mut o = [[0f32; 4]; 8];
    let mut x = [[0f32; 4]; 1];
    let mut files = Files {
        r: &mut r,
        v: &mut v,
        o: &mut o,
        cb: [&[], &[], &[], &[]],
        icb: &[],
        x: &mut x,
    };
    let bind = SampleBind::legacy(None, 0, 1);
    assert_eq!(run(&owned, &mut files, &bind, 8), Err(VmError::Bounds));
    let mut prog = Prog::ps40();
    prog.dcl_temps(1);
    let start = prog.begin(OP_MOV as u32);
    prog.dst(KIND_TEMP as u32, 0);
    prog.src(KIND_INPUT as u32, 8);
    prog.end(start);
    let (owned, _) = load(&mut prog);
    assert_eq!(run(&owned, &mut files, &bind, 8), Err(VmError::Bounds));
}

#[test]
fn resinfo_reports_mip_size() {
    use crate::dxbc::{KIND_RESOURCE, OP_RESINFO, OP_RET};
    use crate::surface::{bind, Format};
    let mut prog = Prog::ps50();
    let start = prog.begin(OP_RESINFO as u32);
    prog.dst(KIND_TEMP as u32, 0);
    prog.imm_u([0, 0, 0, 0]);
    prog.reg0(KIND_RESOURCE as u32, 0);
    prog.end(start);
    let start = prog.begin(OP_RET as u32);
    prog.end(start);
    let (code, _) = load(&mut prog);
    let mut pixels = [0u8; 16];
    let tex = bind(2, 2, 8, Format::R8G8B8A8, &mut pixels).unwrap();
    let mut bind = SampleBind::legacy(Some(&tex), 0, 1);
    bind.mips[0] = 2;
    bind.tex_bound[0] = true;
    let mut r = [[0f32; 4]; 4];
    let mut v = [[0f32; 4]; 2];
    let mut o = [[0f32; 4]; 2];
    let mut x = [[0f32; 4]; 1];
    let mut files = Files {
        r: &mut r,
        v: &mut v,
        o: &mut o,
        cb: [&[], &[], &[], &[]],
        icb: &[],
        x: &mut x,
    };
    assert_eq!(run(&code, &mut files, &bind, 8), Ok(Stop::Return));
    assert_eq!(r[0][0].to_bits(), 2);
    assert_eq!(r[0][1].to_bits(), 2);
    assert_eq!(r[0][3].to_bits(), 2);
}
