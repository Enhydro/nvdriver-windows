//! Explicit Sync / Monitored Fence Timeline (`0x00da` `NV_SEMAPHORE_SURFACE`).
//!
//! Ported from `nvdriver/src/nvidia/src/gpu/sync_timeline.rs` (`#![no_std]`, `#![forbid(unsafe_code)]`).

use nv_win_abi::NvStatus;

pub const CLASS_SEMAPHORE_SURFACE: u32 = 0x00da;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimelineWaiter {
    pub target_value: u64,
    pub fence_token: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SyncTimeline {
    pub current_value: u64,
    pub max_submitted_value: u64,
    pub waiters: [Option<TimelineWaiter>; 16],
}

impl Default for SyncTimeline {
    fn default() -> Self {
        Self::new()
    }
}

impl SyncTimeline {
    pub const fn new() -> Self {
        Self {
            current_value: 0,
            max_submitted_value: 0,
            waiters: [None; 16],
        }
    }

    pub fn register_waiter(
        &mut self,
        target_value: u64,
        fence_token: u64,
    ) -> Result<bool, NvStatus> {
        if fence_token == 0 {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        if self.current_value >= target_value {
            return Ok(true);
        }
        if target_value > self.max_submitted_value {
            self.max_submitted_value = target_value;
        }
        for slot in self.waiters.iter_mut() {
            if slot.is_none() {
                *slot = Some(TimelineWaiter {
                    target_value,
                    fence_token,
                });
                return Ok(false);
            }
        }
        Err(NvStatus::INSUFFICIENT_RESOURCES)
    }

    pub fn advance(&mut self, new_value: u64, signaled_out: &mut [u64]) -> usize {
        if new_value > self.current_value {
            self.current_value = new_value;
        }
        let mut count = 0usize;
        for slot in self.waiters.iter_mut() {
            if let Some(w) = *slot {
                if self.current_value >= w.target_value {
                    if count < signaled_out.len() {
                        match signaled_out.get_mut(count) {
                            Some(dst) => {
                                *dst = w.fence_token;
                                count += 1;
                                *slot = None;
                            }
                            None => break,
                        }
                    } else {
                        break;
                    }
                }
            }
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_signals_monotonically_and_preserves_overflow() {
        let mut tl = SyncTimeline::new();
        assert!(!tl.register_waiter(5, 0x101).unwrap());
        assert!(!tl.register_waiter(10, 0x202).unwrap());
        let mut one = [0u64; 1];
        assert_eq!(tl.advance(10, &mut one), 1);
        assert_eq!(one[0], 0x101);
        assert_eq!(tl.advance(10, &mut one), 1);
        assert_eq!(one[0], 0x202);
        assert_eq!(tl.advance(10, &mut one), 0);
    }
}
