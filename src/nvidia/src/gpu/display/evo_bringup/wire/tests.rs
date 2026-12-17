//! Focused behavioral tests for the EVO bringup wire codecs (`[A]`/`[V]` offline).

use super::super::{Channel, Family, Kind};
use super::*;
use crate::gpu::display::evo_channel_model::{
    ChannelDmaAllocParams, DisplayChannelPushbufferParams, ADDR_SYSMEM,
    CHANNEL_DMA_ALLOC_PARAMS_SIZE, PUSHBUFFER_PARAMS_SIZE,
};

fn core_channel(instance: u32) -> Channel {
    Channel {
        kind: Kind::Core,
        class: 0xc67d,
        handle: 0,
        instance,
    }
}

#[test]
fn r570_wire_supports_only_ga104_r570_by_family_and_command() {
    assert!(R570_CHANNEL_WIRE.supports(Family::Ga104R570));
    assert!(!R570_CHANNEL_WIRE.supports(Family::Gb202));
    assert!(!ChannelWire::verified(Family::Ga104R570, 0, r570).supports(Family::Ga104R570));
}

#[test]
fn allocate_encodes_fresh_channel_params() {
    let channel = core_channel(3);
    let mut scratch = [0xeeu8; 64];
    let out_len = {
        let out = R570_CHANNEL_WIRE
            .encode(channel, WireAction::Allocate, &mut scratch)
            .expect("allocate wire encoding");
        assert_eq!(out.len(), CHANNEL_DMA_ALLOC_PARAMS_SIZE);
        let mut expected = [0u8; CHANNEL_DMA_ALLOC_PARAMS_SIZE];
        let n = ChannelDmaAllocParams::r570_fresh(3, 0)
            .encode(&mut expected)
            .unwrap();
        assert_eq!(n, out.len());
        assert_eq!(&*out, &expected[..]);
        out.len()
    };
    assert!(scratch[out_len..].iter().all(|b| *b == 0xee));
}

#[test]
fn register_encodes_coherent_sysmem_pushbuffer() {
    let channel = core_channel(2);
    let address = 0x0000_0001_2345_6000u64;
    let mut scratch = [0u8; 64];
    let out = R570_CHANNEL_WIRE
        .encode(channel, WireAction::Register(address), &mut scratch)
        .expect("register wire encoding");
    assert_eq!(out.len(), PUSHBUFFER_PARAMS_SIZE);
    let mut expected = [0u8; PUSHBUFFER_PARAMS_SIZE];
    let params = DisplayChannelPushbufferParams::r570_register(
        channel.class,
        channel.instance,
        ADDR_SYSMEM,
        1,
        address,
        u64::from(DEFAULT_RING_BYTES),
    )
    .unwrap();
    assert_eq!(params.encode(&mut expected).unwrap(), out.len());
    assert_eq!(&*out, &expected[..]);
}

#[test]
fn wire_rejects_zero_address_and_short_buffers() {
    let channel = core_channel(2);
    let address = 0x0000_0001_2345_6000u64;
    let mut scratch = [0u8; 64];
    assert!(R570_CHANNEL_WIRE
        .encode(channel, WireAction::Register(0), &mut scratch)
        .is_none());
    let mut short = [0u8; PUSHBUFFER_PARAMS_SIZE - 1];
    assert!(R570_CHANNEL_WIRE
        .encode(channel, WireAction::Register(address), &mut short)
        .is_none());
    let mut short_alloc = [0u8; CHANNEL_DMA_ALLOC_PARAMS_SIZE - 1];
    assert!(R570_CHANNEL_WIRE
        .encode(channel, WireAction::Allocate, &mut short_alloc)
        .is_none());
}
