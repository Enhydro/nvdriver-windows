use super::asm::Prog;
use super::{
    decode_container, decode_shader, parse_container, DxbcError, Stage, KIND_TEMP, OP_ADD, OP_MOV,
    OP_RET,
};

fn decode_one(bytes: &[u8]) -> super::ShaderInfo {
    let mut code = [super::Inst::default(); 32];
    let mut icb = [[0u32; 4]; 4];
    decode_container(bytes, &mut code, &mut icb).unwrap()
}

#[test]
fn container_rejects_bad_magic_and_truncated_chunks() {
    assert_eq!(parse_container(b"XXXX"), Err(DxbcError::Truncated));
    let mut junk = [0u8; 32];
    junk[..4].copy_from_slice(b"NOPE");
    assert_eq!(parse_container(&junk), Err(DxbcError::BadMagic));
    let mut short = [0u8; 40];
    short[..4].copy_from_slice(b"DXBC");
    short[24..28].copy_from_slice(&40u32.to_le_bytes());
    short[28..32].copy_from_slice(&1u32.to_le_bytes());
    short[32..36].copy_from_slice(&36u32.to_le_bytes());
    assert_eq!(parse_container(&short).unwrap_err(), DxbcError::Overflow);
}

#[test]
fn version_token_and_mov_round_trip() {
    let mut prog = Prog::vs40();
    prog.dcl_in(0);
    prog.dcl_out(0);
    let start = prog.begin(OP_MOV as u32);
    prog.dst(2, 0);
    prog.src(1, 0);
    prog.end(start);
    let start = prog.begin(OP_RET as u32);
    prog.end(start);
    let mut blob = [0u8; 512];
    let n = prog.container(&mut blob);
    blob[4] = 0xab;
    let info = decode_one(&blob[..n]);
    assert_eq!(info.stage, Stage::Vs);
    assert_eq!((info.major, info.minor), (4, 0));
    assert!(info.instructions >= 2);

    let mut ps = Prog::ps50();
    ps.dcl_flags();
    let start = ps.begin(OP_RET as u32);
    ps.end(start);
    let mut raw = [0u8; 256];
    let n = ps.container(&mut raw);
    let info = decode_one(&raw[..n]);
    assert_eq!(info.stage, Stage::Ps);
    assert_eq!(info.major, 5);
}

#[test]
fn truncated_and_random_blobs_do_not_panic() {
    let mut prog = Prog::ps40();
    prog.dcl_temps(2);
    let start = prog.begin(OP_ADD as u32);
    prog.dst(KIND_TEMP as u32, 0);
    prog.src(KIND_TEMP as u32, 0);
    prog.src(KIND_TEMP as u32, 1);
    prog.end(start);
    let mut blob = [0u8; 512];
    let n = prog.container(&mut blob);
    let mut code = [super::Inst::default(); 16];
    let mut icb = [[0u32; 4]; 2];
    for len in 0..n {
        let _ = decode_container(&blob[..len], &mut code, &mut icb);
        let _ = decode_shader(&blob[..len], &mut code, &mut icb);
    }
    let mut state = 0xdec0_u32;
    for _ in 0..200 {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        let len = (state as usize % blob.len()).max(1);
        for byte in blob.iter_mut().take(len) {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            *byte = state as u8;
        }
        let _ = decode_container(&blob[..len], &mut code, &mut icb);
    }
}
