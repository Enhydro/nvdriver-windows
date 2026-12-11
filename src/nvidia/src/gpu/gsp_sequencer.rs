//! GSP-RM CPU Sequencer (`GSP_RUN_CPU_SEQUENCER`, event `0x1002`) opcode stream
//! decoder and `MmioAccess` executor for Turing, Ampere, Ada, Hopper, and Blackwell.
//!
//! Ported from `nvdriver/src/nvidia/src/gpu/gsp_sequencer.rs` (`#![no_std]`, `#![forbid(unsafe_code)]`).

use crate::gpu::MmioAccess;
use nv_win_abi::NvStatus;

/// `rpc_run_cpu_sequencer_v17_00` fixed header size (`0x28` bytes, verified in `_nv041260rm` `[A]`).
pub const SEQUENCER_HEADER_BYTES: usize = 0x28;
/// Number of 32-bit slots in `rpc_run_cpu_sequencer_v17_00.regSaveArea` (`0..=7`).
pub const REG_SAVE_AREA_LEN: usize = 8;

/// `GSP_SEQ_BUF_OPCODE` discriminants (`_nv041260rm`).
pub mod opcode {
    pub const REG_WRITE: u32 = 0;
    pub const REG_MODIFY: u32 = 1;
    pub const REG_POLL: u32 = 2;
    pub const DELAY_US: u32 = 3;
    pub const REG_STORE: u32 = 4;
    pub const CORE_RESET: u32 = 5;
    pub const CORE_START: u32 = 6;
    pub const CORE_WAIT_FOR_HALT: u32 = 7;
    pub const CORE_RESUME: u32 = 8;
}

/// Decoded GSP CPU sequencer command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    RegWrite {
        addr: u32,
        val: u32,
    },
    RegModify {
        addr: u32,
        mask: u32,
        val: u32,
    },
    RegPoll {
        addr: u32,
        mask: u32,
        val: u32,
        timeout_us: u32,
        error: u32,
    },
    DelayUs {
        val: u32,
    },
    RegStore {
        addr: u32,
        index: u32,
    },
    CoreReset,
    CoreStart,
    CoreWaitForHalt,
    CoreResume,
}

impl Command {
    /// Returns the payload size in bytes (excluding the 4-byte opcode word).
    pub const fn payload_bytes(op: u32) -> Option<usize> {
        match op {
            opcode::REG_WRITE | opcode::REG_STORE => Some(8),
            opcode::REG_MODIFY => Some(12),
            opcode::REG_POLL => Some(20),
            opcode::DELAY_US => Some(4),
            opcode::CORE_RESET
            | opcode::CORE_START
            | opcode::CORE_WAIT_FOR_HALT
            | opcode::CORE_RESUME => Some(0),
            _ => None,
        }
    }

    /// Decodes one command from `bytes`, returning `(Command, bytes_consumed)`.
    pub fn decode(bytes: &[u8]) -> Result<(Self, usize), NvStatus> {
        if bytes.len() < 4 {
            return Err(NvStatus::INVALID_DATA);
        }
        let op = rd32(bytes, 0)?;
        let payload = Self::payload_bytes(op).ok_or(NvStatus::INVALID_ARGUMENT)?;
        let total = 4 + payload;
        if bytes.len() < total {
            return Err(NvStatus::INVALID_DATA);
        }
        let cmd = match op {
            opcode::REG_WRITE => Self::RegWrite {
                addr: rd32(bytes, 4)?,
                val: rd32(bytes, 8)?,
            },
            opcode::REG_MODIFY => Self::RegModify {
                addr: rd32(bytes, 4)?,
                mask: rd32(bytes, 8)?,
                val: rd32(bytes, 12)?,
            },
            opcode::REG_POLL => Self::RegPoll {
                addr: rd32(bytes, 4)?,
                mask: rd32(bytes, 8)?,
                val: rd32(bytes, 12)?,
                timeout_us: rd32(bytes, 16)?,
                error: rd32(bytes, 20)?,
            },
            opcode::DELAY_US => Self::DelayUs {
                val: rd32(bytes, 4)?,
            },
            opcode::REG_STORE => Self::RegStore {
                addr: rd32(bytes, 4)?,
                index: rd32(bytes, 8)?,
            },
            opcode::CORE_RESET => Self::CoreReset,
            opcode::CORE_START => Self::CoreStart,
            opcode::CORE_WAIT_FOR_HALT => Self::CoreWaitForHalt,
            opcode::CORE_RESUME => Self::CoreResume,
            _ => return Err(NvStatus::INVALID_ARGUMENT),
        };
        Ok((cmd, total))
    }
}

/// Little-endian `u32` at `o`; `INVALID_DATA` when fewer than 4 bytes remain.
fn rd32(bytes: &[u8], o: usize) -> Result<u32, NvStatus> {
    let w = bytes.get(o..o + 4).ok_or(NvStatus::INVALID_DATA)?;
    Ok(u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
}

/// Platform callbacks for sequencer execution beyond raw BAR0 `MmioAccess`.
pub trait SequencerHost: MmioAccess {
    fn delay_us(&mut self, us: u32);
    fn store_reg(&mut self, index: u32, value: u32) -> Result<(), NvStatus>;
    fn core_op(&mut self, op: u32) -> Result<(), NvStatus>;
    /// nouveau (`r535_gsp_msg_run_cpu_sequencer`, `GSP_SEQ_BUF_OPCODE_REG_POLL`) ignores a poll timeout; hosts that
    /// follow it return `true` so a timed-out poll is not an error.
    fn tolerate_poll_timeout(&self) -> bool {
        false
    }
}

/// Executes one decoded sequencer command matching `_nv041260rm` (`kgspRunCpuSequencer`).
fn execute_command(host: &mut impl SequencerHost, cmd: Command) -> Result<(), NvStatus> {
    match cmd {
        Command::RegWrite { addr, val } => host.write32(addr, val),
        Command::RegModify { addr, mask, val } => {
            // Exact `_nv041260rm` semantics: `(~mask & cur) | val` (val is not masked).
            let cur = host.read32(addr);
            if cur == u32::MAX {
                return Err(NvStatus::INSUFFICIENT_RESOURCES);
            }
            host.write32(addr, (cur & !mask) | val);
        }
        Command::RegPoll {
            addr,
            mask,
            val,
            timeout_us,
            error: _,
        } => {
            let max_iters = timeout_us.clamp(1, 1_000_000);
            let mut matched = false;
            for _ in 0..max_iters {
                let cur = host.read32(addr);
                if cur == u32::MAX {
                    return Err(NvStatus::INSUFFICIENT_RESOURCES);
                }
                if (cur & mask) == val {
                    matched = true;
                    break;
                }
                host.delay_us(1);
            }
            if !matched && !host.tolerate_poll_timeout() {
                return Err(NvStatus::TIMEOUT);
            }
        }
        Command::DelayUs { val } => host.delay_us(val),
        Command::RegStore { addr, index } => {
            if index as usize >= REG_SAVE_AREA_LEN {
                return Err(NvStatus::INVALID_ARGUMENT);
            }
            let v = host.read32(addr);
            if v == u32::MAX {
                return Err(NvStatus::INSUFFICIENT_RESOURCES);
            }
            host.store_reg(index, v)?;
        }
        Command::CoreReset => host.core_op(opcode::CORE_RESET)?,
        Command::CoreStart => host.core_op(opcode::CORE_START)?,
        Command::CoreWaitForHalt => host.core_op(opcode::CORE_WAIT_FOR_HALT)?,
        Command::CoreResume => host.core_op(opcode::CORE_RESUME)?,
    }
    Ok(())
}

/// Executes `cmd_count` packed sequencer commands from `stream`.
pub fn execute_stream(
    host: &mut impl SequencerHost,
    stream: &[u8],
    cmd_count: u32,
) -> Result<u32, NvStatus> {
    let mut offset = 0usize;
    let mut executed = 0u32;
    while executed < cmd_count && offset < stream.len() {
        let rest = stream.get(offset..).ok_or(NvStatus::INVALID_DATA)?;
        let (cmd, consumed) = Command::decode(rest)?;
        offset += consumed;
        execute_command(host, cmd)?;
        executed += 1;
    }
    Ok(executed)
}

/// Executes a full `rpc_run_cpu_sequencer_v17_00` (`GSP_RUN_CPU_SEQUENCER`, event `0x1002`)
/// payload matching `_nv041260rm` (`kgspRunCpuSequencer` `[A]`).
pub fn execute_rpc_sequencer(
    host: &mut impl SequencerHost,
    payload: &[u8],
) -> Result<u32, NvStatus> {
    if payload.len() < SEQUENCER_HEADER_BYTES {
        return Err(NvStatus::INVALID_DATA);
    }
    let buffer_size_dword = rd32(payload, 0)?;
    if buffer_size_dword == 0 {
        return Err(NvStatus(0x40)); // NV_ERR_INVALID_STATE
    }
    let cmd_index = rd32(payload, 4)?;
    if cmd_index >= buffer_size_dword {
        return Err(NvStatus::INVALID_DATA);
    }
    let stream_bytes = (cmd_index as usize)
        .checked_mul(4)
        .ok_or(NvStatus::INVALID_DATA)?;
    let stream_end = SEQUENCER_HEADER_BYTES
        .checked_add(stream_bytes)
        .ok_or(NvStatus::INVALID_DATA)?;
    if payload.len() < stream_end {
        return Err(NvStatus::INVALID_DATA);
    }
    let stream = payload
        .get(SEQUENCER_HEADER_BYTES..stream_end)
        .ok_or(NvStatus::INVALID_DATA)?;
    let mut offset = 0usize;
    let mut executed = 0u32;
    while offset < stream.len() {
        let rest = stream.get(offset..).ok_or(NvStatus::INVALID_DATA)?;
        let (cmd, consumed) = Command::decode(rest)?;
        offset += consumed;
        execute_command(host, cmd)?;
        executed += 1;
    }
    Ok(executed)
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::collections::BTreeMap;
    use std::vec;
    use std::vec::Vec;

    #[test]
    fn truncated_commands_fail_closed_before_touching_the_host() {
        // [V] Every opcode decodes with its full payload and is rejected one byte short.
        let mut host = FakeHost::new();
        for op in [
            opcode::REG_WRITE,
            opcode::REG_MODIFY,
            opcode::REG_POLL,
            opcode::DELAY_US,
            opcode::REG_STORE,
        ] {
            let need = Command::payload_bytes(op).unwrap();
            let mut v = vec![0u8; 4 + need];
            v[..4].copy_from_slice(&op.to_le_bytes());
            assert!(Command::decode(&v).is_ok());
            assert_eq!(
                Command::decode(&v[..4 + need - 1]),
                Err(NvStatus::INVALID_DATA)
            );
        }
        assert_eq!(Command::decode(&[0; 3]), Err(NvStatus::INVALID_DATA));

        // A stream cut off inside its only command executes nothing.
        let mut cut = vec![0u8; 6];
        cut[..4].copy_from_slice(&opcode::REG_WRITE.to_le_bytes());
        assert_eq!(
            execute_stream(&mut host, &cut, 1),
            Err(NvStatus::INVALID_DATA)
        );
        assert!(host.regs.is_empty());
        assert_eq!(
            execute_rpc_sequencer(&mut host, &[0; SEQUENCER_HEADER_BYTES - 1]),
            Err(NvStatus::INVALID_DATA)
        );
    }

    struct FakeHost {
        regs: BTreeMap<u32, u32>,
        stored: [u32; REG_SAVE_AREA_LEN],
        core_ops: Vec<u32>,
        delays: u32,
    }

    impl FakeHost {
        fn new() -> Self {
            Self {
                regs: BTreeMap::new(),
                stored: [0; REG_SAVE_AREA_LEN],
                core_ops: Vec::new(),
                delays: 0,
            }
        }
    }

    impl MmioAccess for FakeHost {
        fn read32(&self, offset: u32) -> u32 {
            self.regs.get(&offset).copied().unwrap_or(0)
        }
        fn write32(&mut self, offset: u32, value: u32) {
            self.regs.insert(offset, value);
        }
    }

    impl SequencerHost for FakeHost {
        fn delay_us(&mut self, us: u32) {
            self.delays += us;
        }
        fn store_reg(&mut self, index: u32, value: u32) -> Result<(), NvStatus> {
            self.stored[index as usize] = value;
            Ok(())
        }
        fn core_op(&mut self, op: u32) -> Result<(), NvStatus> {
            self.core_ops.push(op);
            Ok(())
        }
    }

    #[test]
    fn executes_full_cpu_sequencer_rpc_stream() {
        let mut cmds = Vec::new();
        let push = |v: &mut Vec<u8>, w: u32| v.extend_from_slice(&w.to_le_bytes());
        push(&mut cmds, opcode::REG_WRITE);
        push(&mut cmds, 0x110040);
        push(&mut cmds, 0x1234_00ff);
        push(&mut cmds, opcode::REG_MODIFY);
        push(&mut cmds, 0x110040);
        push(&mut cmds, 0x0000_00ff);
        push(&mut cmds, 0x8000_005a);
        push(&mut cmds, opcode::REG_POLL);
        push(&mut cmds, 0x110040);
        push(&mut cmds, 0x0000_00ff);
        push(&mut cmds, 0x0000_005a);
        push(&mut cmds, 10);
        push(&mut cmds, 0x65);
        push(&mut cmds, opcode::DELAY_US);
        push(&mut cmds, 25);
        push(&mut cmds, opcode::REG_STORE);
        push(&mut cmds, 0x110040);
        push(&mut cmds, 2);
        push(&mut cmds, opcode::CORE_RESET);
        push(&mut cmds, opcode::CORE_START);

        let mut payload = Vec::new();
        let dwords = (cmds.len() / 4) as u32;
        push(&mut payload, dwords + 1);
        push(&mut payload, dwords);
        for _ in 0..REG_SAVE_AREA_LEN {
            push(&mut payload, 0);
        }
        payload.extend_from_slice(&cmds);

        let mut host = FakeHost::new();
        assert_eq!(execute_rpc_sequencer(&mut host, &payload), Ok(7));
        assert_eq!(host.regs[&0x110040], 0x9234_005a);
        assert_eq!(host.stored[2], 0x9234_005a);
        assert_eq!(host.delays, 25);
        assert_eq!(host.core_ops, &[opcode::CORE_RESET, opcode::CORE_START]);
    }
}
