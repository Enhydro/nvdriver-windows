use super::{Channel, Family, DEFAULT_RING_BYTES};
use crate::gpu::display::evo_channel_model::{
    self, ChannelDmaAllocParams, DisplayChannelPushbufferParams,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireAction {
    Allocate,
    Register(u64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelRequest {
    pub channel: Channel,
    pub action: WireAction,
}

/// Reuse R570 only for GA104. A different firmware requires a supplied wire encoder.
#[derive(Clone, Copy)]
pub struct ChannelWire {
    family: Family,
    pub(super) pushbuffer_cmd: u32,
    encode: fn(ChannelRequest, &mut [u8]) -> Option<usize>,
}

impl ChannelWire {
    /// Use a verified driver/firmware recipe. The encoder returns the initialized byte count.
    pub const fn verified(
        family: Family,
        pushbuffer_cmd: u32,
        encode: fn(ChannelRequest, &mut [u8]) -> Option<usize>,
    ) -> Self {
        Self {
            family,
            pushbuffer_cmd,
            encode,
        }
    }

    pub(super) fn supports(self, family: Family) -> bool {
        self.family == family && self.pushbuffer_cmd != 0
    }

    pub(super) fn encode(
        self,
        channel: Channel,
        action: WireAction,
        scratch: &mut [u8],
    ) -> Option<&mut [u8]> {
        let count = (self.encode)(ChannelRequest { channel, action }, scratch)?;
        scratch.get_mut(..count)
    }
}

// Unified G5-1 wire encoders (`evo_channel_model`, themselves sourced from
// nvos.h / ctrl2080internal.h / nouveau r570 disp.c). X9 removed the former
// `Unregister` action: no open source ever sends a pushbuffer unregister.
pub const R570_CHANNEL_WIRE: ChannelWire = ChannelWire::verified(
    Family::Ga104R570,
    evo_channel_model::NV2080_CTRL_CMD_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER,
    r570,
);

pub(super) fn r570(request: ChannelRequest, bytes: &mut [u8]) -> Option<usize> {
    match request.action {
        WireAction::Allocate => {
            // Fresh channel: instance + initial PUT 0 + BIT(0) sub-device.
            ChannelDmaAllocParams::r570_fresh(request.channel.instance, 0)
                .encode(bytes)
                .ok()
        }
        WireAction::Register(address) => {
            // 4 KiB host-coherent pushbuffer; the aperture resolves to
            // PHYS_PCI_COHERENT (3) — the D1 fix lands through this call.
            // Zero addresses fail closed (`evo_bringup` validates DMA first).
            DisplayChannelPushbufferParams::r570_register(
                request.channel.class,
                request.channel.instance,
                evo_channel_model::ADDR_SYSMEM,
                1,
                address,
                u64::from(DEFAULT_RING_BYTES),
            )
            .ok()?
            .encode(bytes)
            .ok()
        }
    }
}

#[cfg(test)]
mod tests {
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
    fn register_encodes_coherent_sysmem_pushbuffer_and_rejects_bad_inputs() {
        let channel = core_channel(2);
        let address = 0x0000_0001_2345_6000u64;
        let mut scratch = [0u8; 64];
        {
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
}
