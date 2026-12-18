use super::sampling::{read_f32, read_i32};
use super::*;

#[derive(Clone, Copy, Default)]
pub(super) struct StageBind {
    pub(super) on: bool,
    pub(super) off: u32,
    pub(super) len: u32,
    pub(super) budget: u32,
}

#[derive(Clone, Copy, Default)]
pub(super) struct CbBind {
    pub(super) on: bool,
    pub(super) off: u32,
    pub(super) len: u32,
}

#[derive(Clone, Copy)]
pub(super) struct SampSlot {
    pub(super) on: bool,
    pub(super) filter: u8,
    pub(super) address: u8,
    pub(super) bias: f32,
    pub(super) aniso: u8,
    pub(super) border: [u8; 4],
    pub(super) srgb: bool,
    pub(super) mips: u8,
}

impl Default for SampSlot {
    fn default() -> Self {
        Self {
            on: false,
            filter: 0,
            address: 1,
            bias: 0.0,
            aniso: 1,
            border: [0; 4],
            srgb: false,
            mips: 1,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct IbBind {
    pub(super) on: bool,
    pub(super) format: u16,
    pub(super) off: u32,
    pub(super) len: u32,
}

pub(super) struct Pipe {
    pub(super) depth_on: bool,
    pub(super) depth_write: bool,
    pub(super) depth_func: u8,
    pub(super) depth_fmt: u8,
    pub(super) blend_on: bool,
    pub(super) src_factor: u8,
    pub(super) dst_factor: u8,
    pub(super) blend_op: u8,
    pub(super) write_mask: u8,
    pub(super) filter: u8,
    pub(super) address: u8,
    pub(super) textured: bool,
    pub(super) cull: u8,
    pub(super) front_ccw: bool,
    pub(super) prim_z: f32,
    pub(super) stencil_on: bool,
    pub(super) stencil_read: u8,
    pub(super) stencil_write: u8,
    pub(super) stencil_func: u8,
    pub(super) stencil_fail: u8,
    pub(super) stencil_zfail: u8,
    pub(super) stencil_pass: u8,
    pub(super) stencil_ref: u8,
    pub(super) scissor_on: bool,
    pub(super) sc_left: i32,
    pub(super) sc_top: i32,
    pub(super) sc_right: i32,
    pub(super) sc_bottom: i32,
    pub(super) blend_const: [f32; 4],
    pub(super) instance_id: u32,
    pub(super) depth_bias: i32,
    pub(super) depth_slope: f32,
    pub(super) depth_clamp: f32,
}

impl Default for Pipe {
    fn default() -> Self {
        Self {
            depth_on: false,
            depth_write: true,
            depth_func: 8,
            depth_fmt: 0,
            blend_on: false,
            src_factor: 2,
            dst_factor: 1,
            blend_op: 1,
            write_mask: 0x0f,
            filter: 0,
            address: 1,
            textured: false,
            cull: 0,
            front_ccw: true,
            prim_z: 0.0,
            stencil_on: false,
            stencil_read: 0xff,
            stencil_write: 0xff,
            stencil_func: 8,
            stencil_fail: 1,
            stencil_zfail: 1,
            stencil_pass: 1,
            stencil_ref: 0,
            scissor_on: false,
            sc_left: 0,
            sc_top: 0,
            sc_right: 0,
            sc_bottom: 0,
            blend_const: [1.0, 1.0, 1.0, 1.0],
            instance_id: 0,
            depth_bias: 0,
            depth_slope: 0.0,
            depth_clamp: 0.0,
        }
    }
}

impl Pipe {
    pub(super) fn set_depth(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 4 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        let func = payload[2];
        let fmt = payload[3];
        if payload[1] > 1 || !(1..=8).contains(&func) || !(1..=3).contains(&fmt) {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.depth_on = payload[0] != 0;
        self.depth_write = payload[1] != 0;
        self.depth_func = func;
        self.depth_fmt = fmt;
        Ok(())
    }

    pub(super) fn set_blend(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 8 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        if !(1..=12).contains(&payload[1])
            || !(1..=12).contains(&payload[2])
            || !(1..=5).contains(&payload[3])
            || payload[4] > 0x0f
        {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.blend_on = payload[0] != 0;
        self.src_factor = payload[1];
        self.dst_factor = payload[2];
        self.blend_op = payload[3];
        self.write_mask = payload[4];
        Ok(())
    }

    pub(super) fn set_texture(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 8 || payload[0] > 1 || payload[1] > 2 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.filter = payload[0];
        self.address = payload[1];
        self.textured = true;
        Ok(())
    }

    pub(super) fn set_cull(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 4 || payload[0] > 2 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.cull = payload[0];
        self.front_ccw = payload[1] != 0;
        Ok(())
    }

    pub(super) fn set_depth_value(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 8 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.prim_z = read_f32(payload, 0);
        Ok(())
    }

    pub(super) fn set_depth_bias(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 12 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        let slope = read_f32(payload, 4);
        let clamp = read_f32(payload, 8);
        if !slope.is_finite() || !clamp.is_finite() || !(0.0..=1.0).contains(&clamp) {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.depth_bias = read_i32(payload, 0);
        self.depth_slope = slope;
        self.depth_clamp = clamp;
        Ok(())
    }

    pub(super) fn set_stencil(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 8
            || payload[0] > 1
            || !(1..=8).contains(&payload[3])
            || !(1..=8).contains(&payload[4])
            || !(1..=8).contains(&payload[5])
            || !(1..=8).contains(&payload[6])
        {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.stencil_on = payload[0] != 0;
        self.stencil_read = payload[1];
        self.stencil_write = payload[2];
        self.stencil_func = payload[3];
        self.stencil_fail = payload[4];
        self.stencil_zfail = payload[5];
        self.stencil_pass = payload[6];
        self.stencil_ref = payload[7];
        Ok(())
    }

    pub(super) fn set_scissor_rect(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 20 || payload[0] > 1 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.scissor_on = payload[0] != 0;
        self.sc_left = read_i32(payload, 4);
        self.sc_top = read_i32(payload, 8);
        self.sc_right = read_i32(payload, 12);
        self.sc_bottom = read_i32(payload, 16);
        Ok(())
    }

    pub(super) fn set_blend_const(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 16 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.blend_const = [
            read_f32(payload, 0),
            read_f32(payload, 4),
            read_f32(payload, 8),
            read_f32(payload, 12),
        ];
        Ok(())
    }
}

pub(super) const VARYINGS: usize = 8;

pub(super) type PsColor = ([u8; 4], [[u8; 4]; 3]);
