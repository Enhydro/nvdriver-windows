//! Deterministic robustness fuzz for NVCS cmdstream decode and the
//! software reference executor (P-Muse-6). Evidence `[V]` offline
//! only: public APIs only, fixed xorshift seeds, no external crates.
//!
//! Coverage:
//! - `replay` / `replay_limited` / `for_each` on random buffers of
//!   every length `0..=2048` (sampled) and on streams with v1 and v2
//!   headers, random versions/totals, and every record type
//!   truncated at every byte;
//! - every truncation and single-bit corruption of a valid stream
//!   containing every record type;
//! - writer API (`CmdStream::push`/`reserve`/`write_at`) under
//!   random record kinds and payload sizes;
//! - `refexec::execute` replay of random valid-ish streams into a
//!   small framebuffer with sentinel guard bytes past the surface:
//!   no panic and no write outside the bound surface.
//!
//! Panics in UMD-owned code are recorded as `#[ignore]` reproducers
//! for the owner (see docs/FUZZ_SUITE.md); this suite does not edit
//! `umd/src`.

use nvdriver_umd64::cmdstream::{
    for_each, replay, replay_limited, CmdStream, StreamError, Summary, REC_CLEAR_DSV,
    REC_CLEAR_RTV, REC_CONSTANT_BUFFERS, REC_COPY_SUBRESOURCE, REC_DRAW, REC_DRAW_INDEXED,
    REC_FF_VERTICES, REC_INDEX_BUFFER, REC_PRESENT, REC_RENDER_TARGETS, REC_SAMPLERS, REC_SCISSORS,
    REC_SHADER_RESOURCES, REC_TOPOLOGY, REC_UPDATE_SUBRESOURCE, REC_VERTEX_BUFFERS, REC_VIEWPORTS,
    VERSION, VERSION_V2,
};
use nvdriver_umd64::refexec::{execute, ExecError};
use nvdriver_umd64::state::PipelineTracker;
use nvdriver_umd64::surface::{bind, Format};

/// Tiny deterministic xorshift64 PRNG (fixed seeds; no external crates).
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
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
    fn u32v(&mut self) -> u32 {
        self.next_u64() as u32
    }
}

fn replay_all(bytes: &[u8]) {
    let mut tracker = PipelineTracker::new();
    let _ = replay(bytes, &mut tracker);
    let mut tracker = PipelineTracker::new();
    let _ = replay_limited(bytes, &mut tracker, VERSION);
    let mut tracker = PipelineTracker::new();
    let _ = replay_limited(bytes, &mut tracker, VERSION_V2);
    let _ = for_each(bytes, VERSION_V2, |_kind, _payload| Ok(()));
    let _ = for_each(bytes, VERSION, |_kind, _payload| Ok(()));
}

/// Builds a valid stream containing every record type (v2 records make
/// it a version-2 stream), modeled on the refexec unit-test helpers.
fn valid_stream() -> Vec<u8> {
    let mut stream = CmdStream::<4096>::new();
    let mut push = |kind: u16, payload: &[u8]| {
        stream.push(kind, payload).expect("valid record push");
    };
    push(REC_TOPOLOGY, &3u32.to_le_bytes());
    let mut viewports = [0u8; 26];
    viewports[0..2].copy_from_slice(&1u16.to_le_bytes());
    viewports[10..14].copy_from_slice(&8f32.to_le_bytes());
    viewports[14..18].copy_from_slice(&8f32.to_le_bytes());
    viewports[22..26].copy_from_slice(&1f32.to_le_bytes());
    push(REC_VIEWPORTS, &viewports);
    let mut scissors = [0u8; 18];
    scissors[0..2].copy_from_slice(&1u16.to_le_bytes());
    scissors[10..14].copy_from_slice(&8i32.to_le_bytes());
    scissors[14..18].copy_from_slice(&8i32.to_le_bytes());
    push(REC_SCISSORS, &scissors);
    push(REC_RENDER_TARGETS, &[1, 0]);
    for kind in [REC_CONSTANT_BUFFERS, REC_SHADER_RESOURCES, REC_SAMPLERS] {
        push(kind, &[0, 0, 1, 0]);
    }
    let mut vertex_buffers = [0u8; 8];
    vertex_buffers[2..4].copy_from_slice(&1u16.to_le_bytes());
    vertex_buffers[4..8].copy_from_slice(&16u32.to_le_bytes());
    push(REC_VERTEX_BUFFERS, &vertex_buffers);
    let mut index_buffer = [0u8; 8];
    index_buffer[0..4].copy_from_slice(&42u32.to_le_bytes());
    push(REC_INDEX_BUFFER, &index_buffer);
    let mut ff = [0u8; 6 + 48];
    ff[0..4].copy_from_slice(&[255, 0, 0, 255]);
    ff[4..6].copy_from_slice(&6u16.to_le_bytes());
    let xy: [f32; 12] = [
        -1.0, 1.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0, -1.0, -1.0, -1.0,
    ];
    for (i, value) in xy.iter().enumerate() {
        ff[6 + i * 4..6 + i * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    push(REC_FF_VERTICES, &ff);
    let mut draw = [0u8; 8];
    draw[0..4].copy_from_slice(&6u32.to_le_bytes());
    push(REC_DRAW, &draw);
    push(REC_DRAW_INDEXED, &[0u8; 12]);
    push(REC_PRESENT, &[0u8; 12]);
    let mut clear = [0u8; 24];
    clear[0..4].copy_from_slice(&0u32.to_le_bytes());
    clear[20..24].copy_from_slice(&[255, 0, 0, 255]);
    push(REC_CLEAR_RTV, &clear);
    push(REC_CLEAR_DSV, &[0u8; 20]);
    push(REC_COPY_SUBRESOURCE, &clear);
    push(REC_UPDATE_SUBRESOURCE, &clear);
    stream.bytes().to_vec()
}

include!("fuzz_cmdstream/cmdstream_core.rs");
include!("fuzz_cmdstream/dxbc_shader_vm.rs");
include!("fuzz_cmdstream/nvcs_bind_cb_mrt.rs");
include!("fuzz_cmdstream/nvcs_varyings_slots_p1_34.rs");
include!("fuzz_cmdstream/nvcs_slots_p1_33.rs");
include!("fuzz_cmdstream/clear_resolve_sampler.rs");
