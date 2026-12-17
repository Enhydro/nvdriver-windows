//! Focused behavioral tests for the scripted DP sink model (`[V]` offline).

use super::*;
use crate::gpu::display::dp_link_model::LinkRate;
use crate::gpu::display::edid::parse_base_block;
use nv_win_abi::rm_display_ctrl::{
    DpAuxchCtrl, NV0073_CTRL_DP_AUXCH_CMD_REQ_READ, NV0073_CTRL_DP_AUXCH_CMD_REQ_WRITE,
    NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX, NV0073_CTRL_DP_AUXCH_REPLY_ACK,
    NV0073_CTRL_DP_AUXCH_REPLY_I2C_NACK, NV0073_CTRL_DP_AUXCH_REPLY_INVALID_ARGUMENT,
};
use nv_win_abi::Wire;

const DISPLAY_ID: u32 = 0x800;

fn request(cmd: u32, addr: u32, data: [u8; 16], size: u32) -> [u8; DpAuxchCtrl::SIZE] {
    let req = DpAuxchCtrl {
        subdevice: 0,
        display_id: DISPLAY_ID,
        addr_only: false,
        cmd,
        addr,
        data,
        size,
        reply: 0,
        retry_ms: 0,
    };
    let mut out = [0u8; DpAuxchCtrl::SIZE];
    req.encode(&mut out).unwrap();
    out
}

fn transact(sink: &mut SimDpSink, req: &[u8]) -> Result<DpAuxchCtrl, AuxError> {
    let mut resp = [0u8; DpAuxchCtrl::SIZE];
    let n = sink.aux_transact(req, &mut resp)?;
    assert_eq!(n, DpAuxchCtrl::SIZE);
    DpAuxchCtrl::decode(&resp).map_err(|_| AuxError::BadRequest)
}

fn aux_read_raw(sink: &mut SimDpSink, addr: u32, len: u8) -> Result<DpAuxchCtrl, AuxError> {
    let req = request(
        NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX | NV0073_CTRL_DP_AUXCH_CMD_REQ_READ,
        addr,
        [0u8; 16],
        u32::from(len) - 1,
    );
    transact(sink, &req)
}

fn aux_write_raw(sink: &mut SimDpSink, addr: u32, data: &[u8]) -> Result<DpAuxchCtrl, AuxError> {
    let mut buf = [0u8; 16];
    for (dst, src) in buf.iter_mut().zip(data.iter()) {
        *dst = *src;
    }
    let req = request(
        NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX | NV0073_CTRL_DP_AUXCH_CMD_REQ_WRITE,
        addr,
        buf,
        (data.len() - 1) as u32,
    );
    transact(sink, &req)
}

fn read_byte(sink: &mut SimDpSink, addr: u32) -> u8 {
    let reply = aux_read_raw(sink, addr, 1).unwrap();
    assert_eq!(reply.reply, NV0073_CTRL_DP_AUXCH_REPLY_ACK);
    assert_eq!(reply.size, 1);
    reply.data[0]
}

fn write_byte(sink: &mut SimDpSink, addr: u32, value: u8) {
    let reply = aux_write_raw(sink, addr, &[value]).unwrap();
    assert_eq!(reply.reply, NV0073_CTRL_DP_AUXCH_REPLY_ACK);
}

fn write_lanes_all(sink: &mut SimDpSink, value: u8) {
    for addr in 0x103..=0x106 {
        write_byte(sink, addr, value);
    }
}

fn train_clean(sink: &mut SimDpSink, rate: u8, lanes: u8) {
    write_byte(sink, 0x600, 0x01);
    write_byte(sink, 0x100, rate);
    write_byte(sink, 0x101, lanes);
    write_lanes_all(sink, 0x01);
    write_byte(sink, 0x102, 0x01);
    assert_eq!(read_byte(sink, 0x202), 0x00);
    assert_eq!(read_byte(sink, 0x202), 0x11);
    write_byte(sink, 0x102, 0x02);
    assert_eq!(read_byte(sink, 0x202), 0x11);
    assert_eq!(read_byte(sink, 0x202), 0x77);
    assert_eq!(read_byte(sink, 0x203), 0x77);
}

fn i2c_write(sink: &mut SimDpSink, slave: u8, data: &[u8]) -> Result<DpAuxchCtrl, AuxError> {
    let mut buf = [0u8; 16];
    for (dst, src) in buf.iter_mut().zip(data.iter()) {
        *dst = *src;
    }
    let req = request(
        NV0073_CTRL_DP_AUXCH_CMD_REQ_WRITE,
        u32::from(slave),
        buf,
        (data.len() - 1) as u32,
    );
    transact(sink, &req)
}

fn i2c_read(sink: &mut SimDpSink, slave: u8, offset: u8, len: u8) -> Result<DpAuxchCtrl, AuxError> {
    let mut data = [0u8; 16];
    data[0] = offset;
    let req = request(
        NV0073_CTRL_DP_AUXCH_CMD_REQ_READ,
        u32::from(slave),
        data,
        u32::from(len) - 1,
    );
    transact(sink, &req)
}

fn read_edid_block(sink: &mut SimDpSink, segment: u8, base_offset: u8) -> [u8; 128] {
    let reply = i2c_write(sink, I2C_ADDR_EDDC_SEGMENT, &[segment]).unwrap();
    assert_eq!(reply.reply, NV0073_CTRL_DP_AUXCH_REPLY_ACK);
    let mut block = [0u8; 128];
    for (chunk, slot) in block.chunks_mut(16).enumerate() {
        let offset = base_offset.wrapping_add((chunk * 16) as u8);
        let reply = i2c_read(sink, I2C_ADDR_EDID, offset, 16).unwrap();
        assert_eq!(reply.reply, NV0073_CTRL_DP_AUXCH_REPLY_ACK);
        assert_eq!(reply.size, 16);
        slot.copy_from_slice(&reply.data);
    }
    block
}

#[test]
fn canned_edid_is_checksummed_and_parseable_over_i2c() {
    let mut sink = SimDpSink::new(SinkProfile::CleanHbr3x4);
    let base = read_edid_block(&mut sink, 0, 0);
    assert_eq!(
        &base[..8],
        &[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]
    );
    assert!(parse_base_block(&base).is_ok());
    assert_eq!(base.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)), 0);

    let cta = read_edid_block(&mut sink, 0, 128);
    assert_eq!(cta[0], 0x02);
    assert_eq!(cta[1], 0x03);
    assert_eq!(cta.iter().fold(0u8, |sum, b| sum.wrapping_add(*b)), 0);
    assert_eq!((SIM_EDID_BLOCKS, SIM_EDID_LEN), (2, 256));
}

fn aux_read_request() -> [u8; DpAuxchCtrl::SIZE] {
    request(
        NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX | NV0073_CTRL_DP_AUXCH_CMD_REQ_READ,
        0,
        [0; 16],
        0,
    )
}

#[test]
fn aux_transact_rejects_truncated_buffers() {
    let mut sink = SimDpSink::new(SinkProfile::CleanHbr3x4);
    let mut short_reply = [0u8; 47];
    let mut full_reply = [0u8; 48];
    let req = aux_read_request();
    assert_eq!(
        sink.aux_transact(&req, &mut short_reply),
        Err(AuxError::Truncated)
    );
    assert_eq!(
        sink.aux_transact(&req[..47], &mut full_reply),
        Err(AuxError::BadRequest)
    );
}

#[test]
fn aux_transact_rejects_oversized_size_and_bad_i2c_targets() {
    let mut sink = SimDpSink::new(SinkProfile::CleanHbr3x4);
    // size+1 == 17 exceeds the 16-byte AUX payload cap.
    let oversized = request(
        NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX | NV0073_CTRL_DP_AUXCH_CMD_REQ_READ,
        0,
        [0; 16],
        16,
    );
    let reply = transact(&mut sink, &oversized).unwrap();
    assert_eq!(reply.reply, NV0073_CTRL_DP_AUXCH_REPLY_INVALID_ARGUMENT);
    assert_eq!(reply.size, 0);

    let unknown = i2c_read(&mut sink, 0x51, 0, 1).unwrap();
    assert_eq!(unknown.reply, NV0073_CTRL_DP_AUXCH_REPLY_I2C_NACK);
    assert_eq!(unknown.size, 0);

    let segment_read = i2c_read(&mut sink, I2C_ADDR_EDDC_SEGMENT, 0, 1).unwrap();
    assert_eq!(segment_read.reply, NV0073_CTRL_DP_AUXCH_REPLY_I2C_NACK);

    let edid_write = i2c_write(&mut sink, I2C_ADDR_EDID, &[0]).unwrap();
    assert_eq!(edid_write.reply, NV0073_CTRL_DP_AUXCH_REPLY_I2C_NACK);
}

#[test]
fn dpcd_reads_and_writes_roundtrip_and_count_aux_reads() {
    let mut sink = SimDpSink::new(SinkProfile::CleanHbr3x4);
    assert_eq!(sink.aux_read_count(), 0);

    let caps = aux_read_raw(&mut sink, 0x000, 4).unwrap();
    assert_eq!(caps.reply, NV0073_CTRL_DP_AUXCH_REPLY_ACK);
    assert_eq!(caps.size, 4);
    assert_eq!(&caps.data[..4], &[0x12, 0x1e, 0x04, 0x01]);
    assert_eq!(sink.aux_read_count(), 1);

    write_byte(&mut sink, 0x100, 0x14);
    assert_eq!(read_byte(&mut sink, 0x100), 0x14);
    write_byte(&mut sink, 0x101, 0x02);
    assert_eq!(read_byte(&mut sink, 0x101), 0x02);
    write_byte(&mut sink, 0x600, 0x00);
    assert_eq!(read_byte(&mut sink, 0x600), 0x00);
    write_byte(&mut sink, 0x600, 0x01);
    assert_eq!(read_byte(&mut sink, 0x600), 0x01);
}

#[test]
fn clean_training_script_reaches_hbr3x4_and_latches_link() {
    let mut sink = SimDpSink::new(SinkProfile::CleanHbr3x4);
    train_clean(&mut sink, 0x1e, 0x04);
    assert_eq!(sink.trained_link(), Some((LinkRate::Hbr3, 4)));
    assert_eq!(read_byte(&mut sink, 0x204), 0x01);

    // Re-writing the lane count with the post-LT grant bit must not drop
    // the latched training (DPLib read-modify-write path).
    write_byte(&mut sink, 0x101, 0x24);
    assert_eq!(sink.trained_link(), Some((LinkRate::Hbr3, 4)));

    // Changing only the grant bit still preserves the trained link; an
    // actual lane-count change drops it.
    write_byte(&mut sink, 0x101, 0x02);
    assert_eq!(sink.trained_link(), None);
}

#[test]
fn marginal_cable_profile_falls_back_to_hbr2_after_cr_retries() {
    let mut marginal = SimDpSink::new(SinkProfile::MarginalCable);
    write_byte(&mut marginal, 0x600, 0x01);
    write_byte(&mut marginal, 0x100, 0x1e);
    write_byte(&mut marginal, 0x101, 0x04);
    write_lanes_all(&mut marginal, 0x01);
    write_byte(&mut marginal, 0x102, 0x01);
    let _ = read_byte(&mut marginal, 0x202);
    assert_eq!(read_byte(&mut marginal, 0x202), 0x00);
    write_byte(&mut marginal, 0x100, 0x14);
    write_byte(&mut marginal, 0x102, 0x01);
    assert_eq!(read_byte(&mut marginal, 0x202), 0x00);
    assert_eq!(read_byte(&mut marginal, 0x202), 0x11);
    write_byte(&mut marginal, 0x102, 0x02);
    let _ = read_byte(&mut marginal, 0x202);
    assert_eq!(read_byte(&mut marginal, 0x202), 0x77);
    assert_eq!(marginal.trained_link(), Some((LinkRate::Hbr2, 4)));
}

#[test]
fn cr_stuck_profile_never_trains() {
    let mut cr_stuck = SimDpSink::new(SinkProfile::CrStuck);
    write_byte(&mut cr_stuck, 0x100, 0x14);
    write_byte(&mut cr_stuck, 0x101, 0x04);
    write_lanes_all(&mut cr_stuck, 0x01);
    write_byte(&mut cr_stuck, 0x102, 0x01);
    let _ = read_byte(&mut cr_stuck, 0x202);
    assert_eq!(read_byte(&mut cr_stuck, 0x202), 0x00);
    assert_eq!(cr_stuck.trained_link(), None);
}

#[test]
fn eq_stuck_profile_stalls_at_cr_done() {
    let mut eq_stuck = SimDpSink::new(SinkProfile::EqStuck);
    write_byte(&mut eq_stuck, 0x100, 0x14);
    write_byte(&mut eq_stuck, 0x101, 0x04);
    write_lanes_all(&mut eq_stuck, 0x01);
    write_byte(&mut eq_stuck, 0x102, 0x01);
    let _ = read_byte(&mut eq_stuck, 0x202);
    assert_eq!(read_byte(&mut eq_stuck, 0x202), 0x11);
    write_byte(&mut eq_stuck, 0x102, 0x02);
    let _ = read_byte(&mut eq_stuck, 0x202);
    assert_eq!(read_byte(&mut eq_stuck, 0x202), 0x11);
    assert_eq!(eq_stuck.trained_link(), None);
}

#[test]
fn flaky_aux_profiles_inject_defer_nack_and_timeout() {
    let req = aux_read_request();
    let mut defer = SimDpSink::new(SinkProfile::FlakyAux {
        defer_every: 1,
        nack_every: 0,
        timeout_every: 0,
    });
    assert_eq!(transact(&mut defer, &req), Err(AuxError::Defer));
    let mut nack = SimDpSink::new(SinkProfile::FlakyAux {
        defer_every: 0,
        nack_every: 1,
        timeout_every: 0,
    });
    assert_eq!(transact(&mut nack, &req), Err(AuxError::Nack));
    let mut timeout = SimDpSink::new(SinkProfile::FlakyAux {
        defer_every: 0,
        nack_every: 0,
        timeout_every: 1,
    });
    assert_eq!(transact(&mut timeout, &req), Err(AuxError::Timeout));
}

#[test]
fn flaky_aux_periodic_defer_recovers_on_next_attempt() {
    let req = aux_read_request();
    let mut periodic = SimDpSink::new(SinkProfile::FlakyAux {
        defer_every: 2,
        nack_every: 0,
        timeout_every: 0,
    });
    assert_eq!(transact(&mut periodic, &req), Err(AuxError::Defer));
    assert!(transact(&mut periodic, &req).is_ok());
}

#[test]
fn link_loss_after_reads_drops_trained_state() {
    let mut loss = SimDpSink::new(SinkProfile::LinkLossAfterReads(2));
    assert!(aux_read_raw(&mut loss, 0x000, 1).is_ok());
    assert!(!loss.dropped);
    assert!(aux_read_raw(&mut loss, 0x000, 1).is_ok());
    assert_eq!(read_byte(&mut loss, 0x204), 0x80);
    assert_eq!(read_byte(&mut loss, 0x205), 0x00);
    assert_eq!(read_byte(&mut loss, 0x202), 0x00);
    assert_eq!(read_byte(&mut loss, 0x600), 0x01);
}

#[test]
fn post_lt_adjust_once_cycle_and_stuck_scripts_clear_or_persist() {
    let mut once = SimDpSink::new(SinkProfile::PostLtAdjustOnce { vs: 2, pe: 1 });
    train_clean(&mut once, 0x1e, 0x04);
    assert_eq!(read_byte(&mut once, 0x002), 0x24);
    assert_eq!(read_byte(&mut once, 0x204), 0x01);
    write_byte(&mut once, 0x101, 0x24);
    assert_eq!(read_byte(&mut once, 0x101), 0x24);
    assert_eq!(read_byte(&mut once, 0x204), 0x03);
    assert_eq!(read_byte(&mut once, 0x206), 0x66);
    assert_eq!(read_byte(&mut once, 0x207), 0x66);
    write_lanes_all(&mut once, 0x06);
    assert_eq!(read_byte(&mut once, 0x204), 0x01);

    let mut cycle = SimDpSink::new(SinkProfile::PostLtAdjustCycle);
    train_clean(&mut cycle, 0x1e, 0x04);
    write_byte(&mut cycle, 0x101, 0x24);
    assert_eq!(read_byte(&mut cycle, 0x204), 0x03);
    assert_eq!(read_byte(&mut cycle, 0x206), 0x22);
    write_lanes_all(&mut cycle, 0x02);
    assert_eq!(read_byte(&mut cycle, 0x206), 0x33);

    let mut stuck = SimDpSink::new(SinkProfile::PostLtAdjustStuck);
    train_clean(&mut stuck, 0x1e, 0x04);
    assert_eq!(read_byte(&mut stuck, 0x204), 0x01);
    write_byte(&mut stuck, 0x101, 0x24);
    assert_eq!(read_byte(&mut stuck, 0x204), 0x03);
    assert_eq!(read_byte(&mut stuck, 0x206), 0xff);
    write_lanes_all(&mut stuck, 0x0f);
    assert_eq!(read_byte(&mut stuck, 0x204), 0x03);
}

#[test]
fn power_d3_clears_status_and_link_then_d0_reports_powered_only() {
    let mut sink = SimDpSink::new(SinkProfile::CleanHbr3x4);
    train_clean(&mut sink, 0x1e, 0x04);
    assert_eq!(sink.trained_link(), Some((LinkRate::Hbr3, 4)));

    write_byte(&mut sink, 0x600, 0x00);
    assert_eq!(read_byte(&mut sink, 0x600), 0x00);
    assert_eq!(sink.trained_link(), None);
    assert_eq!(read_byte(&mut sink, 0x202), 0x00);
    assert_eq!(read_byte(&mut sink, 0x205), 0x00);

    write_byte(&mut sink, 0x600, 0x01);
    assert_eq!(read_byte(&mut sink, 0x600), 0x01);
    assert_eq!(read_byte(&mut sink, 0x205), 0x01);
    assert_eq!(sink.trained_link(), None);
}
