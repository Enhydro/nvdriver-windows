//! Test-only token assembler. Builds containers from numeric opcodes.
//! Not a compiler, and not used outside `cfg(test)`.

use super::{
    Inst, Operand, KIND_CB, KIND_IMM32, KIND_INPUT, KIND_OUTPUT, KIND_RESOURCE, KIND_SAMPLER,
    OP_DCL_CONSTANT_BUFFER, OP_DCL_GLOBAL_FLAGS, OP_DCL_INPUT, OP_DCL_INPUT_PS, OP_DCL_OUTPUT,
    OP_DCL_RESOURCE, OP_DCL_SAMPLER, OP_DCL_TEMPS,
};

pub struct Prog {
    d: [u32; 96],
    n: usize,
}

impl Prog {
    pub fn vs40() -> Self {
        Self::stage(1, 4, 0)
    }

    pub fn ps40() -> Self {
        Self::stage(0, 4, 0)
    }

    pub fn ps50() -> Self {
        Self::stage(0, 5, 0)
    }

    pub fn cs50() -> Self {
        Self::stage(5, 5, 0)
    }

    fn stage(kind: u32, major: u32, minor: u32) -> Self {
        let mut prog = Self { d: [0; 96], n: 2 };
        prog.d[0] = (kind << 16) | ((major & 0xf) << 4) | (minor & 0xf);
        prog
    }

    pub fn begin(&mut self, op: u32) -> usize {
        let at = self.n;
        self.push(op & 0x7ff);
        at
    }

    pub fn begin_nz(&mut self, op: u32) -> usize {
        let at = self.begin(op);
        self.d[at] |= 1 << 18;
        at
    }

    pub fn end(&mut self, start: usize) {
        let len = (self.n - start) as u32;
        self.d[start] |= (len & 0x7f) << 24;
    }

    pub fn or_op(&mut self, start: usize, bits: u32) {
        self.d[start] |= bits;
    }

    pub fn push(&mut self, value: u32) {
        self.d[self.n] = value;
        self.n += 1;
    }

    pub fn dst(&mut self, kind: u32, index: u32) {
        self.dst_mask(kind, index, 0xf);
    }

    pub fn dst_mask(&mut self, kind: u32, index: u32, mask: u32) {
        self.push(2 | ((mask & 0xf) << 4) | (kind << 12) | (1 << 20));
        self.push(index);
    }

    pub fn src_cb(&mut self, slot: u32, elem: u32) {
        self.push(2 | (1 << 2) | (0xe4 << 4) | ((KIND_CB as u32) << 12) | (2 << 20));
        self.push(slot);
        self.push(elem);
    }

    pub fn src(&mut self, kind: u32, index: u32) {
        self.push(2 | (1 << 2) | (0xe4 << 4) | (kind << 12) | (1 << 20));
        self.push(index);
    }

    pub fn src_swizzle(&mut self, kind: u32, index: u32, packed: u32) {
        self.push(2 | (1 << 2) | ((packed & 0xff) << 4) | (kind << 12) | (1 << 20));
        self.push(index);
    }

    pub fn reg0(&mut self, kind: u32, index: u32) {
        self.push((kind << 12) | (1 << 20));
        self.push(index);
    }

    pub fn imm_f(&mut self, value: [f32; 4]) {
        self.imm_u([
            value[0].to_bits(),
            value[1].to_bits(),
            value[2].to_bits(),
            value[3].to_bits(),
        ]);
    }

    pub fn imm_u(&mut self, value: [u32; 4]) {
        self.push(2 | (1 << 2) | (0xe4 << 4) | (KIND_IMM32 as u32) << 12);
        for lane in value {
            self.push(lane);
        }
    }

    pub fn dcl_temps(&mut self, count: u32) {
        let start = self.begin(OP_DCL_TEMPS as u32);
        self.push(count);
        self.end(start);
    }

    pub fn dcl_in(&mut self, index: u32) {
        let start = self.begin(OP_DCL_INPUT as u32);
        self.dst(KIND_INPUT as u32, index);
        self.end(start);
    }

    pub fn dcl_ps(&mut self, index: u32) {
        let start = self.begin(OP_DCL_INPUT_PS as u32);
        self.or_op(start, 2 << 11);
        self.dst(KIND_INPUT as u32, index);
        self.end(start);
    }

    pub fn dcl_out(&mut self, index: u32) {
        let start = self.begin(OP_DCL_OUTPUT as u32);
        self.dst(KIND_OUTPUT as u32, index);
        self.end(start);
    }

    pub fn dcl_cb(&mut self) {
        self.dcl_cb_slot(0);
    }

    pub fn dcl_cb_slot(&mut self, slot: u32) {
        let start = self.begin(OP_DCL_CONSTANT_BUFFER as u32);
        self.push(2 | (0xf << 4) | ((KIND_CB as u32) << 12) | (2 << 20));
        self.push(slot);
        self.push(0);
        self.end(start);
    }

    pub fn dcl_tex(&mut self) {
        let start = self.begin(OP_DCL_RESOURCE as u32);
        self.or_op(start, 3 << 11);
        self.reg0(KIND_RESOURCE as u32, 0);
        self.push(0);
        self.end(start);
    }

    pub fn dcl_samp(&mut self) {
        let start = self.begin(OP_DCL_SAMPLER as u32);
        self.reg0(KIND_SAMPLER as u32, 0);
        self.end(start);
    }

    pub fn dcl_flags(&mut self) {
        let start = self.begin(OP_DCL_GLOBAL_FLAGS as u32);
        self.end(start);
    }

    pub fn container(&mut self, out: &mut [u8]) -> usize {
        self.d[1] = self.n as u32;
        let shader_bytes = self.n * 4;
        let chunk = 36usize;
        let total = chunk + 8 + shader_bytes;
        for byte in out.iter_mut().take(total) {
            *byte = 0;
        }
        out[..4].copy_from_slice(b"DXBC");
        out[20..24].copy_from_slice(&1u32.to_le_bytes());
        out[24..28].copy_from_slice(&(total as u32).to_le_bytes());
        out[28..32].copy_from_slice(&1u32.to_le_bytes());
        out[32..36].copy_from_slice(&(chunk as u32).to_le_bytes());
        out[chunk..chunk + 4].copy_from_slice(b"SHDR");
        out[chunk + 4..chunk + 8].copy_from_slice(&(shader_bytes as u32).to_le_bytes());
        for (index, word) in self.d.iter().enumerate().take(self.n) {
            let at = chunk + 8 + index * 4;
            out[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        total
    }
}

pub fn words_of(inst: &Inst) -> (u16, u8) {
    (inst.op, inst.src_n)
}

pub fn operand_kind(op: &Operand) -> u8 {
    op.kind
}
