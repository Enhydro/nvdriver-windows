//! Pre-GSP LS PMU boot and DMEM bootstrap INIT message parser
//! (aligned with `nvdriver/src/nvidia/src/gpu/pmu_init.rs`).
#![forbid(unsafe_code)]

use super::falcon::{FalconUnit, PMU_BASE};
use crate::gpu::MmioAccess;
use nv_win_abi::NvStatus;

pub const PMU_INIT_UNIT: u8 = 0x0f;
pub const PMU_INIT_MIN_LEN: usize = 4 + 0x23;
pub const PMU_QUEUE_HEAD0: u32 = PMU_BASE + 0x04a0;
pub const PMU_QUEUE_TAIL0: u32 = PMU_BASE + 0x04b0;
pub const PMU_MSGQ_HEAD: u32 = PMU_BASE + 0x04c8;
pub const PMU_MSGQ_TAIL: u32 = PMU_BASE + 0x04cc;

/// Decoded PMU queue descriptor from the PMU INIT message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PmuQueueDesc {
    pub index: u8,
    pub dmem_offset: u32,
    pub size_bytes: u32,
}

/// Decoded PMU bootstrap state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PmuInitState {
    pub queues: [PmuQueueDesc; 3],
    pub acknowledged: bool,
    pub msgq_tail: u32,
}

/// Starts LS PMU and validates a 39-byte (`0x0f` unit) PMU INIT DMEM message frame.
pub fn boot_and_parse_pmu_init(
    mmio: &mut impl MmioAccess,
    init_frame: &[u8],
) -> Result<PmuInitState, NvStatus> {
    if init_frame.len() < PMU_INIT_MIN_LEN {
        return Err(NvStatus::INVALID_ARGUMENT);
    }
    let unit = init_frame[0];
    let frame_len = usize::from(init_frame[1]);
    if unit != PMU_INIT_UNIT || frame_len < PMU_INIT_MIN_LEN || frame_len > init_frame.len() {
        return Err(NvStatus::INVALID_ARGUMENT);
    }

    // Start LS PMU (does not halt: enters RTOS event loop).
    let _ = FalconUnit::PMU.start(mmio, 0, false, 1)?;

    // Parse 3 standard queues (HPQ, LPQ, MSGQ) at fixed offsets inside the INIT payload.
    let mut queues = [PmuQueueDesc {
        index: 0,
        dmem_offset: 0,
        size_bytes: 0,
    }; 3];
    for (i, q) in queues.iter_mut().enumerate() {
        let base = 8 + i * 8;
        // `frame_len >= PMU_INIT_MIN_LEN (39)` already covers bytes 8..32.
        let words = match init_frame.get(base..base + 8) {
            Some(w) => w,
            None => return Err(NvStatus::INVALID_ARGUMENT),
        };
        let off = u32::from_le_bytes([words[0], words[1], words[2], words[3]]);
        let sz = u32::from_le_bytes([words[4], words[5], words[6], words[7]]);
        *q = PmuQueueDesc {
            index: i as u8,
            dmem_offset: off,
            size_bytes: sz,
        };
    }

    let aligned_tail = (frame_len as u32).next_multiple_of(4);
    mmio.write32(PMU_MSGQ_TAIL, aligned_tail);

    Ok(PmuInitState {
        queues,
        acknowledged: true,
        msgq_tail: aligned_tail,
    })
}

/// Builds a valid synthetic PMU INIT message frame for offline tests.
pub fn encode_pmu_init_frame(out: &mut [u8; 40], hpq_off: u32, lpq_off: u32, msgq_off: u32) {
    out.fill(0);
    out[0] = PMU_INIT_UNIT;
    out[1] = PMU_INIT_MIN_LEN as u8;
    let offs = [hpq_off, lpq_off, msgq_off];
    for (i, &off) in offs.iter().enumerate() {
        let b = 8 + i * 8;
        if let Some(dst) = out.get_mut(b..b + 8) {
            let (lo, hi) = dst.split_at_mut(4);
            lo.copy_from_slice(&off.to_le_bytes());
            hi.copy_from_slice(&0x100u32.to_le_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records every register write; reads back the last written value.
    #[derive(Default)]
    struct WriteLogMmio {
        writes: [(u32, u32); 16],
        count: usize,
    }

    impl WriteLogMmio {
        fn written(&self, offset: u32) -> Option<u32> {
            self.writes[..self.count]
                .iter()
                .find(|(o, _)| *o == offset)
                .map(|(_, v)| *v)
        }
    }

    impl MmioAccess for WriteLogMmio {
        fn read32(&self, offset: u32) -> u32 {
            self.written(offset).unwrap_or(0)
        }

        fn write32(&mut self, offset: u32, value: u32) {
            if let Some(slot) = self.writes.get_mut(self.count) {
                *slot = (offset, value);
                self.count += 1;
            }
        }
    }

    fn frame_with_len(len: u8) -> [u8; 40] {
        let mut f = [0u8; 40];
        encode_pmu_init_frame(&mut f, 0x400, 0x500, 0x600);
        f[1] = len;
        f
    }

    #[test]
    fn rejects_short_or_mismatched_frames_before_any_mmio() {
        // [V] Frame validation fails closed and touches no register.
        let mut bad_unit = frame_with_len(PMU_INIT_MIN_LEN as u8);
        bad_unit[0] = 0;
        let small_len = frame_with_len(PMU_INIT_MIN_LEN as u8 - 1);
        let big_len = frame_with_len(41);
        for frame in [&bad_unit[..], &small_len[..], &big_len[..]] {
            let mut mmio = WriteLogMmio::default();
            assert_eq!(
                boot_and_parse_pmu_init(&mut mmio, frame),
                Err(NvStatus::INVALID_ARGUMENT)
            );
            assert_eq!(mmio.count, 0, "invalid frame must not reach hardware");
        }
        let mut mmio = WriteLogMmio::default();
        assert_eq!(
            boot_and_parse_pmu_init(&mut mmio, &frame_with_len(39)[..38]),
            Err(NvStatus::INVALID_ARGUMENT)
        );
        assert_eq!(mmio.count, 0);
    }

    #[test]
    fn minimum_frame_decodes_three_queues() {
        // [V] A 39-byte frame (the minimum) still carries all three 8-byte queue descriptors.
        let frame = frame_with_len(PMU_INIT_MIN_LEN as u8);
        let mut mmio = WriteLogMmio::default();
        let state = boot_and_parse_pmu_init(&mut mmio, &frame[..PMU_INIT_MIN_LEN]).unwrap();
        let offsets: [u32; 3] = [
            state.queues[0].dmem_offset,
            state.queues[1].dmem_offset,
            state.queues[2].dmem_offset,
        ];
        assert_eq!(offsets, [0x400, 0x500, 0x600]);
        for (i, q) in state.queues.iter().enumerate() {
            assert_eq!(usize::from(q.index), i);
        }
        assert!(state.queues.iter().all(|q| q.size_bytes == 0x100));
        assert_eq!(
            state.msgq_tail, 40,
            "frame length rounds up to a dword multiple"
        );
        assert!(mmio.written(PMU_MSGQ_TAIL).is_some());
    }
}
