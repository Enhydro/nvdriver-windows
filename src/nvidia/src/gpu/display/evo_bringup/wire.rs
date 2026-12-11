use super::{Channel, Family, DEFAULT_RING_BYTES};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireAction {
    Allocate,
    Register(u64),
    Unregister,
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

// source: ampere.rs:1378–1390,1419–1423,1491–1510; nouveau r570/disp.c:16–75
pub const R570_CHANNEL_WIRE: ChannelWire =
    ChannelWire::verified(Family::Ga104R570, 0x2080_0a58, r570);

pub(super) fn r570(request: ChannelRequest, bytes: &mut [u8]) -> Option<usize> {
    match request.action {
        WireAction::Allocate => {
            let payload = bytes.first_chunk_mut::<40>()?;
            payload.fill(0);
            payload[0..4].copy_from_slice(&request.channel.instance.to_le_bytes());
            payload[32..36].copy_from_slice(&1u32.to_le_bytes());
            Some(payload.len())
        }
        WireAction::Register(address) => {
            let payload = bytes.first_chunk_mut::<56>()?;
            payload.fill(0);
            payload[0..4].copy_from_slice(&1u32.to_le_bytes());
            payload[8..16].copy_from_slice(&address.to_le_bytes());
            payload[16..24].copy_from_slice(&(u64::from(DEFAULT_RING_BYTES) - 1).to_le_bytes());
            payload[24..28].copy_from_slice(&1u32.to_le_bytes());
            payload[28..32].copy_from_slice(&request.channel.class.to_le_bytes());
            payload[32..36].copy_from_slice(&request.channel.instance.to_le_bytes());
            payload[36] = 1;
            payload[40..44].copy_from_slice(&2u32.to_le_bytes());
            payload[48..52].copy_from_slice(&1u32.to_le_bytes());
            Some(payload.len())
        }
        WireAction::Unregister => {
            // source: disp_channel.c:854–856,897–905 (valid=false request).
            // Firmware retirement semantics require platform validation.
            let payload = bytes.first_chunk_mut::<56>()?;
            payload.fill(0);
            payload[28..32].copy_from_slice(&request.channel.class.to_le_bytes());
            payload[32..36].copy_from_slice(&request.channel.instance.to_le_bytes());
            payload[48..52].copy_from_slice(&1u32.to_le_bytes());
            Some(payload.len())
        }
    }
}
