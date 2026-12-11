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
        cb0: &[],
        icb: &[],
        x: &mut x,
    };
    let bind = SampleBind {
        texture: None,
        filter: 0,
        address: 1,
    };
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
