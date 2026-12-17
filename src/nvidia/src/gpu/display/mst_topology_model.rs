//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` DisplayPort MST
//! (Multi-Stream Transport) + multi-monitor topology routing model.
//!
//! Sideband message framing (RAD, CRC4/CRC8, named requests), a deterministic
//! VCPI timeslot allocator with PBN math via `dp_link_model`, and a
//! head/SOR/endpoint routing planner with single-owner invariants and clean
//! hot-unplug. The KMD owns every AUX sideband transaction; this module only
//! builds bytes and decides allocations.
//!
//! Provenance: public VESA DP 1.2+ MST structure descriptions (RAD
//! nibble paths, MTP 64-slot payload with slot 0 reserved, PBN bandwidth
//! units, named sideband requests). The NOUVEAU tree has no MST sideband
//! code to cite, so every numeric request ID, header bit position, and CRC
//! polynomial below is a documented model choice, UNVERIFIED against the
//! wire spec, and round-trip-tested here — never asserted as stock behavior.
//! NVIDIA GSP-RM MST control IDs/layouts are likewise UNVERIFIED (see the
//! doc); this module never issues RM controls.
//!
//! WI-10 audit status: the pinning table in `docs/MST_TOPOLOGY_MODEL.md`
//! assigns `UNVERIFIED-RETAIN-CORE-ONLY` to every numeric request ID,
//! header bit, CRC polynomial/seed, and RAD/PBN/VCPI layout item in this
//! file (no public DP MST section text is pinned in-tree and nouveau has
//! no MST sideband code). These items stay symbolic and must never flow
//! into a hardware-ready/attach verdict; kernel code performs zero MST
//! sideband transactions pre-gate-5 (the existing single direct-stream RAD
//! decision in `QueryChildRelations` is log-only).
//!
//! Evidence: every row `[A]` static analysis only. No VM/HW execution.

use super::dp_link_model::{available_mbps, required_mbps, LinkRate};

/// Max RAD nibbles per path (model bound; UNVERIFIED vs the wire spec).
pub const MAX_RAD_NIBBLES: usize = 7;
/// Max ports described per LINK_ADDRESS reply (model bound).
pub const MAX_SB_PORTS: usize = 8;
/// MTP payload slots: 64 total, slot 0 reserved -> usable 1..=63.
pub const MAX_VCPI_SLOTS: usize = 63;
/// Max VCPI allocations tracked (one per MST stream).
pub const MAX_VCPI_ALLOCS: usize = 8;
/// Max routable heads (Rust `0..4`).
pub const MAX_ROUTE_HEADS: usize = 4;
/// Sideband body cap (RAD + payload).
pub const MAX_SB_BODY: usize = 64;

/// Sideband request IDs. Symbolic model values, UNVERIFIED on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SbRequest {
    LinkAddress,
    EnumPathResources,
    AllocatePayload,
    QueryPayload,
    ClearPayloadTable,
    ConnStatusNotify,
    RemoteDpcdRead,
    RemoteDpcdWrite,
    PowerUpPhy,
    PowerDownPhy,
}

impl SbRequest {
    pub const fn code(self) -> u8 {
        match self {
            Self::LinkAddress => 0x01,
            Self::EnumPathResources => 0x02,
            Self::AllocatePayload => 0x03,
            Self::QueryPayload => 0x04,
            Self::ClearPayloadTable => 0x05,
            Self::ConnStatusNotify => 0x06,
            Self::RemoteDpcdRead => 0x07,
            Self::RemoteDpcdWrite => 0x08,
            Self::PowerUpPhy => 0x09,
            Self::PowerDownPhy => 0x0a,
        }
    }

    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            0x01 => Some(Self::LinkAddress),
            0x02 => Some(Self::EnumPathResources),
            0x03 => Some(Self::AllocatePayload),
            0x04 => Some(Self::QueryPayload),
            0x05 => Some(Self::ClearPayloadTable),
            0x06 => Some(Self::ConnStatusNotify),
            0x07 => Some(Self::RemoteDpcdRead),
            0x08 => Some(Self::RemoteDpcdWrite),
            0x09 => Some(Self::PowerUpPhy),
            0x0a => Some(Self::PowerDownPhy),
            _ => None,
        }
    }
}

/// Relative address: nibble path from the MST root (empty = SST direct).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rad {
    pub nibbles: [u8; MAX_RAD_NIBBLES],
    pub len: usize,
}

impl Rad {
    pub const fn direct() -> Self {
        Self {
            nibbles: [0; MAX_RAD_NIBBLES],
            len: 0,
        }
    }

    pub fn is_direct(&self) -> bool {
        self.len == 0
    }
}

/// Sideband codec errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SbError {
    BadLength,
    BadRad,
    BadCrc,
    UnknownRequest,
    Truncated,
}

/// CRC-4/ITU (poly x^4+x+1 = 0x3, init 0) over header bytes.
/// Model choice, UNVERIFIED against the wire spec.
pub fn crc4_itu(data: &[u8]) -> u8 {
    let mut crc: u8 = 0;
    let mut i = 0;
    while i < data.len() {
        let mut b = match data.get(i) {
            Some(&b) => b,
            None => break,
        };
        let mut k = 0;
        while k < 8 {
            let bit = (crc >> 3) & 1 ^ (b >> 7) & 1;
            crc = (crc << 1) & 0x0f;
            if bit != 0 {
                crc ^= 0x03;
            }
            b <<= 1;
            k += 1;
        }
        i += 1;
    }
    crc & 0x0f
}

/// CRC-8/SMBUS (poly 0x07, init 0) over body bytes.
/// Model choice, UNVERIFIED against the wire spec.
pub fn crc8_smbus(data: &[u8]) -> u8 {
    let mut crc: u8 = 0;
    let mut i = 0;
    while i < data.len() {
        let b = match data.get(i) {
            Some(&b) => b,
            None => break,
        };
        crc ^= b;
        let mut k = 0;
        while k < 8 {
            if crc & 0x80 != 0 {
                crc = (crc << 1) ^ 0x07;
            } else {
                crc <<= 1;
            }
            k += 1;
        }
        i += 1;
    }
    crc
}

/// Encode a RAD into bytes: [nibble_count][packed nibbles...].
/// Nibbles pack big-endian, two per byte, high nibble first.
pub fn encode_rad(rad: &Rad, out: &mut [u8]) -> Result<usize, SbError> {
    if rad.len > MAX_RAD_NIBBLES {
        return Err(SbError::BadRad);
    }
    let nbytes = rad.len.div_ceil(2);
    let total = match 1usize.checked_add(nbytes) {
        Some(t) => t,
        None => return Err(SbError::BadRad),
    };
    if out.len() < total {
        return Err(SbError::BadLength);
    }
    match out.get_mut(0) {
        Some(s) => *s = rad.len as u8,
        None => return Err(SbError::BadLength),
    }
    let mut i = 0;
    while i < rad.len {
        let hi = match rad.nibbles.get(i) {
            Some(&n) if n < 16 => n,
            _ => return Err(SbError::BadRad),
        };
        let lo = if i + 1 < rad.len {
            match rad.nibbles.get(i + 1) {
                Some(&n) if n < 16 => n,
                _ => return Err(SbError::BadRad),
            }
        } else {
            0
        };
        match out.get_mut(1 + i / 2) {
            Some(s) => *s = (hi << 4) | lo,
            None => return Err(SbError::BadLength),
        }
        i += 2;
    }
    Ok(total)
}

/// Decode a RAD from bytes. Returns (rad, bytes consumed).
pub fn decode_rad(buf: &[u8]) -> Result<(Rad, usize), SbError> {
    if buf.is_empty() {
        return Err(SbError::Truncated);
    }
    let n = match buf.first() {
        Some(&n) if (n as usize) <= MAX_RAD_NIBBLES => n as usize,
        _ => return Err(SbError::BadRad),
    };
    let nbytes = n.div_ceil(2);
    let total = match 1usize.checked_add(nbytes) {
        Some(t) => t,
        None => return Err(SbError::BadRad),
    };
    if buf.len() < total {
        return Err(SbError::Truncated);
    }
    let mut rad = Rad::direct();
    rad.len = n;
    let mut i = 0;
    while i < n {
        let b = match buf.get(1 + i / 2) {
            Some(&b) => b,
            None => return Err(SbError::Truncated),
        };
        let nib = if i % 2 == 0 {
            (b >> 4) & 0x0f
        } else {
            b & 0x0f
        };
        match rad.nibbles.get_mut(i) {
            Some(s) => *s = nib,
            None => return Err(SbError::BadRad),
        }
        i += 1;
    }
    Ok((rad, total))
}

/// Packed sideband packet: 3-byte header + body + CRC8.
/// Header (model layout, UNVERIFIED): byte0 = SOMT(7)|EOMT(6)|SEQ(1:0),
/// byte1 = body length, byte2 low nibble = CRC4 over bytes 0..1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SbPacket {
    pub bytes: [u8; 4 + MAX_SB_BODY + 1],
    pub len: usize,
}

/// Pack a single-chunk message (SOM+EOM set, SEQ 0).
pub fn pack_message(req: SbRequest, body: &[u8]) -> Result<SbPacket, SbError> {
    if body.len() > MAX_SB_BODY {
        return Err(SbError::BadLength);
    }
    let mut pkt = SbPacket {
        bytes: [0u8; 4 + MAX_SB_BODY + 1],
        len: 0,
    };
    let h0: u8 = 0x80 | 0x40; // SOM + EOM, SEQ 0
    match pkt.bytes.get_mut(0..2) {
        Some(h) => {
            h[0] = h0;
            h[1] = body.len() as u8;
        }
        None => return Err(SbError::BadLength),
    }
    let hdr = [h0, body.len() as u8];
    let c4 = crc4_itu(&hdr);
    match pkt.bytes.get_mut(2) {
        Some(s) => *s = c4 & 0x0f,
        None => return Err(SbError::BadLength),
    }
    // Byte 3 carries the request code; body follows at byte 4.
    match pkt.bytes.get_mut(3) {
        Some(s) => *s = req.code(),
        None => return Err(SbError::BadLength),
    }
    let mut i = 0;
    while i < body.len() {
        let b = match body.get(i) {
            Some(&b) => b,
            None => return Err(SbError::BadLength),
        };
        match pkt.bytes.get_mut(4 + i) {
            Some(s) => *s = b,
            None => return Err(SbError::BadLength),
        }
        i += 1;
    }
    let end = 4 + body.len();
    // CRC8 over request code + body (same fold as crc8_smbus/unpack).
    let mut crc: u8 = 0;
    let mut j = 3;
    while j < end {
        let b = match pkt.bytes.get(j) {
            Some(&b) => b,
            None => return Err(SbError::BadLength),
        };
        crc ^= b;
        let mut k = 0;
        while k < 8 {
            if crc & 0x80 != 0 {
                crc = (crc << 1) ^ 0x07;
            } else {
                crc <<= 1;
            }
            k += 1;
        }
        j += 1;
    }
    match pkt.bytes.get_mut(end) {
        Some(s) => *s = crc,
        None => return Err(SbError::BadLength),
    }
    pkt.len = end + 1;
    Ok(pkt)
}

/// Unpack and verify: returns (request, body slice bounds as start+len).
pub fn unpack_message(pkt: &SbPacket) -> Result<(SbRequest, usize, usize), SbError> {
    if pkt.len < 5 || pkt.len > pkt.bytes.len() {
        return Err(SbError::BadLength);
    }
    let h0 = match pkt.bytes.first() {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    let body_len = match pkt.bytes.get(1) {
        Some(&b) => b as usize,
        None => return Err(SbError::Truncated),
    };
    if pkt.len != 4 + body_len + 1 {
        return Err(SbError::BadLength);
    }
    let hdr = [h0, body_len as u8];
    let want_c4 = match pkt.bytes.get(2) {
        Some(&b) => b & 0x0f,
        None => return Err(SbError::Truncated),
    };
    if crc4_itu(&hdr) != want_c4 {
        return Err(SbError::BadCrc);
    }
    let code = match pkt.bytes.get(3) {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    let req = match SbRequest::from_code(code) {
        Some(r) => r,
        None => return Err(SbError::UnknownRequest),
    };
    // Verify CRC8 over code + body.
    let mut acc: u8 = 0;
    let mut j = 3;
    let end = 4 + body_len;
    while j < end {
        let b = match pkt.bytes.get(j) {
            Some(&b) => b,
            None => return Err(SbError::Truncated),
        };
        acc ^= b;
        let mut k = 0;
        while k < 8 {
            if acc & 0x80 != 0 {
                acc = (acc << 1) ^ 0x07;
            } else {
                acc <<= 1;
            }
            k += 1;
        }
        j += 1;
    }
    let got = match pkt.bytes.get(end) {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    if acc != got {
        return Err(SbError::BadCrc);
    }
    Ok((req, 4, body_len))
}

/// Port entry in a LINK_ADDRESS reply (model subset; GUID truncated to
/// 8 bytes, UNVERIFIED).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SbPort {
    pub port_number: u8,
    pub peer_mst_capable: bool,
    pub ddps: bool,
    pub guid: [u8; 8],
}

pub const LINK_ADDRESS_PORT_STRIDE: usize = 11;

/// Encode one LINK_ADDRESS port entry (11 bytes).
pub fn encode_sb_port(port: &SbPort, out: &mut [u8]) -> Result<usize, SbError> {
    if out.len() < LINK_ADDRESS_PORT_STRIDE {
        return Err(SbError::BadLength);
    }
    match out.get_mut(0) {
        Some(s) => *s = port.port_number,
        None => return Err(SbError::BadLength),
    }
    let flags: u8 = (u8::from(port.peer_mst_capable) << 1) | u8::from(port.ddps);
    match out.get_mut(1) {
        Some(s) => *s = flags,
        None => return Err(SbError::BadLength),
    }
    // Byte 2 is reserved and must be written as 0 (see `decode_sb_port`):
    // never leave a caller-supplied buffer's prior contents in place.
    match out.get_mut(2) {
        Some(s) => *s = 0,
        None => return Err(SbError::BadLength),
    }
    let mut i = 0;
    while i < 8 {
        let b = match port.guid.get(i) {
            Some(&b) => b,
            None => return Err(SbError::BadLength),
        };
        match out.get_mut(3 + i) {
            Some(s) => *s = b,
            None => return Err(SbError::BadLength),
        }
        i += 1;
    }
    Ok(LINK_ADDRESS_PORT_STRIDE)
}

/// Decode one LINK_ADDRESS port entry. GUID byte 2 reserved (must be 0).
pub fn decode_sb_port(buf: &[u8]) -> Result<SbPort, SbError> {
    if buf.len() < LINK_ADDRESS_PORT_STRIDE {
        return Err(SbError::Truncated);
    }
    let port_number = match buf.first() {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    let flags = match buf.get(1) {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    let mut guid = [0u8; 8];
    let mut i = 0;
    while i < 8 {
        match buf.get(3 + i) {
            Some(&b) => match guid.get_mut(i) {
                Some(s) => *s = b,
                None => return Err(SbError::BadLength),
            },
            None => return Err(SbError::Truncated),
        }
        i += 1;
    }
    Ok(SbPort {
        port_number,
        peer_mst_capable: (flags & 0x02) != 0,
        ddps: (flags & 0x01) != 0,
        guid,
    })
}

/// ENUM_PATH_RESOURCES reply: total vs available PBN (u16 LE each).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PathResources {
    pub full_pbn: u16,
    pub avail_pbn: u16,
}

pub fn encode_path_resources(r: &PathResources, out: &mut [u8]) -> Result<usize, SbError> {
    if out.len() < 4 {
        return Err(SbError::BadLength);
    }
    let fb = r.full_pbn.to_le_bytes();
    let ab = r.avail_pbn.to_le_bytes();
    match out.get_mut(0..4) {
        Some(s) => {
            s[0] = fb[0];
            s[1] = fb[1];
            s[2] = ab[0];
            s[3] = ab[1];
        }
        None => return Err(SbError::BadLength),
    }
    Ok(4)
}

pub fn decode_path_resources(buf: &[u8]) -> Result<PathResources, SbError> {
    if buf.len() < 4 {
        return Err(SbError::Truncated);
    }
    let f0 = match buf.first() {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    let f1 = match buf.get(1) {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    let a0 = match buf.get(2) {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    let a1 = match buf.get(3) {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    Ok(PathResources {
        full_pbn: u16::from_le_bytes([f0, f1]),
        avail_pbn: u16::from_le_bytes([a0, a1]),
    })
}

/// ALLOCATE_PAYLOAD request: port, VCPI id, PBN (u16 LE).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AllocatePayloadReq {
    pub port: u8,
    pub vcpi: u8,
    pub pbn: u16,
}

pub fn encode_allocate_payload(req: &AllocatePayloadReq, out: &mut [u8]) -> Result<usize, SbError> {
    if out.len() < 4 || req.vcpi == 0 {
        return Err(SbError::BadLength);
    }
    let pb = req.pbn.to_le_bytes();
    match out.get_mut(0..4) {
        Some(s) => {
            s[0] = req.port;
            s[1] = req.vcpi;
            s[2] = pb[0];
            s[3] = pb[1];
        }
        None => return Err(SbError::BadLength),
    }
    Ok(4)
}

pub fn decode_allocate_payload(buf: &[u8]) -> Result<AllocatePayloadReq, SbError> {
    if buf.len() < 4 {
        return Err(SbError::Truncated);
    }
    let port = match buf.first() {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    let vcpi = match buf.get(1) {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    if vcpi == 0 {
        return Err(SbError::BadLength);
    }
    let p0 = match buf.get(2) {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    let p1 = match buf.get(3) {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    Ok(AllocatePayloadReq {
        port,
        vcpi,
        pbn: u16::from_le_bytes([p0, p1]),
    })
}

/// CONNECTION_STATUS_NOTIFY: guid + port + connected + legacy flag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConnStatusNotify {
    pub guid: [u8; 8],
    pub port: u8,
    pub connected: bool,
    pub legacy: bool,
}

pub fn encode_conn_status(n: &ConnStatusNotify, out: &mut [u8]) -> Result<usize, SbError> {
    if out.len() < 10 {
        return Err(SbError::BadLength);
    }
    let mut i = 0;
    while i < 8 {
        let b = match n.guid.get(i) {
            Some(&b) => b,
            None => return Err(SbError::BadLength),
        };
        match out.get_mut(i) {
            Some(s) => *s = b,
            None => return Err(SbError::BadLength),
        }
        i += 1;
    }
    match out.get_mut(8..10) {
        Some(s) => {
            s[0] = n.port;
            s[1] = u8::from(n.connected) | (u8::from(n.legacy) << 1);
        }
        None => return Err(SbError::BadLength),
    }
    Ok(10)
}

pub fn decode_conn_status(buf: &[u8]) -> Result<ConnStatusNotify, SbError> {
    if buf.len() < 10 {
        return Err(SbError::Truncated);
    }
    let mut guid = [0u8; 8];
    let mut i = 0;
    while i < 8 {
        match buf.get(i) {
            Some(&b) => match guid.get_mut(i) {
                Some(s) => *s = b,
                None => return Err(SbError::BadLength),
            },
            None => return Err(SbError::Truncated),
        }
        i += 1;
    }
    let port = match buf.get(8) {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    let flags = match buf.get(9) {
        Some(&b) => b,
        None => return Err(SbError::Truncated),
    };
    Ok(ConnStatusNotify {
        guid,
        port,
        connected: (flags & 0x01) != 0,
        legacy: (flags & 0x02) != 0,
    })
}

/// PBN for a mode: ceil(required_mbps * 64 / link payload), min 1.
/// FEC scales the 8b/10b availability by 250/256 (policy, UNVERIFIED).
pub fn stream_pbn(pixel_clock_khz: u32, bpp: u32, rate: LinkRate, lanes: u8, fec: bool) -> u64 {
    let need = required_mbps(pixel_clock_khz, bpp);
    let mut avail = available_mbps(rate, lanes);
    if fec {
        avail = avail * 250 / 256;
    }
    if avail == 0 {
        return u64::MAX;
    }
    let pbn = (need * 64).div_ceil(avail);
    if pbn == 0 {
        1
    } else {
        pbn
    }
}

/// One VCPI allocation: contiguous slots [start, start+len) in 1..=63.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VcpiAlloc {
    pub vcpi: u8,
    pub start: u8,
    pub len: u8,
    pub endpoint: u8,
}

/// Contiguous VCPI slot allocator with compaction on free.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VcpiTable {
    pub used: [bool; 64],
    pub allocs: [Option<VcpiAlloc>; MAX_VCPI_ALLOCS],
    pub alloc_len: usize,
    pub next_vcpi: u8,
}

impl Default for VcpiTable {
    fn default() -> Self {
        Self::new()
    }
}

impl VcpiTable {
    pub const fn new() -> Self {
        Self {
            used: [false; 64],
            allocs: [None; MAX_VCPI_ALLOCS],
            alloc_len: 0,
            next_vcpi: 1,
        }
    }

    pub fn used_slots(&self) -> usize {
        let mut n = 0;
        let mut i = 1;
        while i < 64 {
            if let Some(&true) = self.used.get(i) {
                n += 1;
            }
            i += 1;
        }
        n
    }

    /// First-fit contiguous run of `len` slots in 1..=63.
    fn first_fit(&self, len: u8) -> Option<u8> {
        if len == 0 || len > MAX_VCPI_SLOTS as u8 {
            return None;
        }
        let mut start: u8 = 1;
        while start as usize + len as usize <= 64 {
            let mut ok = true;
            let mut k = 0;
            while k < len {
                let idx = start.checked_add(k)? as usize;
                match self.used.get(idx) {
                    Some(&false) => {}
                    _ => {
                        ok = false;
                        break;
                    }
                }
                k += 1;
            }
            if ok {
                return Some(start);
            }
            start += 1;
        }
        None
    }

    /// Allocate `pbn` slots (capped to 63) for an endpoint.
    pub fn allocate(&mut self, endpoint: u8, pbn: u64) -> Result<VcpiAlloc, MstError> {
        if pbn == 0 || pbn > MAX_VCPI_SLOTS as u64 {
            return Err(MstError::SlotsExhausted);
        }
        if self.alloc_len >= MAX_VCPI_ALLOCS {
            return Err(MstError::TooManyStreams);
        }
        let start = match self.first_fit(pbn as u8) {
            Some(s) => s,
            None => return Err(MstError::SlotsExhausted),
        };
        let vcpi = self.next_vcpi;
        if vcpi == 0 {
            return Err(MstError::SlotsExhausted);
        }
        let mut k = 0u8;
        while k < pbn as u8 {
            let idx = start.saturating_add(k) as usize;
            match self.used.get_mut(idx) {
                Some(s) => *s = true,
                None => return Err(MstError::SlotsExhausted),
            }
            k += 1;
        }
        let alloc = VcpiAlloc {
            vcpi,
            start,
            len: pbn as u8,
            endpoint,
        };
        match self.allocs.get_mut(self.alloc_len) {
            Some(s) => *s = Some(alloc),
            None => return Err(MstError::TooManyStreams),
        }
        self.alloc_len += 1;
        self.next_vcpi = self.next_vcpi.wrapping_add(1);
        if self.next_vcpi == 0 {
            self.next_vcpi = 1;
        }
        Ok(alloc)
    }

    /// Free by VCPI id; holes are reused by first-fit (compaction by reuse).
    pub fn free(&mut self, vcpi: u8) -> Result<(), MstError> {
        let mut i = 0;
        while i < self.alloc_len {
            if matches!(self.allocs.get(i), Some(Some(a)) if a.vcpi == vcpi) {
                let alloc = match self.allocs.get(i) {
                    Some(Some(a)) => *a,
                    _ => return Err(MstError::UnknownVcpi),
                };
                let mut k = 0u8;
                while k < alloc.len {
                    let idx = alloc.start.saturating_add(k) as usize;
                    if let Some(s) = self.used.get_mut(idx) {
                        *s = false;
                    }
                    k += 1;
                }
                // Swap-remove to keep the list dense.
                let last = self.alloc_len - 1;
                if i != last {
                    let moved = match self.allocs.get(last) {
                        Some(&v) => v,
                        None => return Err(MstError::UnknownVcpi),
                    };
                    if let Some(s) = self.allocs.get_mut(i) {
                        *s = moved;
                    }
                }
                if let Some(s) = self.allocs.get_mut(last) {
                    *s = None;
                }
                self.alloc_len -= 1;
                return Ok(());
            }
            i += 1;
        }
        Err(MstError::UnknownVcpi)
    }
}

/// Routing errors (NOT numeric status; the KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MstError {
    TooManyHeads,
    DepthExceeded,
    UnknownEndpoint,
    SorConflict,
    SlotsExhausted,
    TooManyStreams,
    UnknownVcpi,
    NoLink,
}

/// One routable endpoint: SST direct or an MST RAD leaf, with its SOR.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Endpoint {
    pub id: u8,
    pub rad: Rad,
    pub sor: u8,
    pub present: bool,
}

/// One head-to-endpoint assignment with its VCPI slots.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RouteAssignment {
    pub head: u8,
    pub endpoint: u8,
    pub sor: u8,
    pub vcpi: u8,
    pub slot_start: u8,
    pub slot_len: u8,
}

/// Desired head mapping input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeadRequest {
    pub head: u8,
    pub endpoint: u8,
    pub pixel_clock_khz: u32,
    pub bpp: u32,
}

/// Deterministic multi-monitor route plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RoutePlan {
    pub routes: [Option<RouteAssignment>; MAX_ROUTE_HEADS],
    pub len: usize,
}

impl RoutePlan {
    pub const fn empty() -> Self {
        Self {
            routes: [None; MAX_ROUTE_HEADS],
            len: 0,
        }
    }
}

/// Plan head -> endpoint routes: single-owner SOR/VCPI, contiguous slots,
/// no overlaps. Unplug = simply omit the endpoint; its slots/SOR release.
///
/// Atomic: allocations are staged on a copy of `table` and committed only
/// when every request plans successfully, so any error leaves the caller's
/// table untouched (no slots, VCPI ids, or `next_vcpi` consumed).
pub fn plan_routes(
    requests: &[HeadRequest],
    endpoints: &[Endpoint],
    table: &mut VcpiTable,
    rate: LinkRate,
    lanes: u8,
    fec: bool,
) -> Result<RoutePlan, MstError> {
    if requests.len() > MAX_ROUTE_HEADS {
        return Err(MstError::TooManyHeads);
    }
    // Stage on a copy: every early return below discards `staged`, so the
    // caller's table is mutated only by the commit at the end.
    let mut staged = *table;
    let mut plan = RoutePlan::empty();
    let mut i = 0;
    while i < requests.len() {
        let req = match requests.get(i) {
            Some(&r) => r,
            None => return Err(MstError::UnknownEndpoint),
        };
        if req.head as usize >= MAX_ROUTE_HEADS {
            return Err(MstError::TooManyHeads);
        }
        // Endpoint lookup.
        let mut ep: Option<Endpoint> = None;
        let mut e = 0;
        while e < endpoints.len() {
            match endpoints.get(e) {
                Some(&c) if c.id == req.endpoint && c.present => ep = Some(c),
                _ => {}
            }
            e += 1;
        }
        let ep = match ep {
            Some(c) => c,
            None => return Err(MstError::UnknownEndpoint),
        };
        if ep.rad.len > MAX_RAD_NIBBLES {
            return Err(MstError::DepthExceeded);
        }
        // Single-owner SOR: no two heads on one SOR.
        let mut j = 0;
        while j < plan.len {
            match plan.routes.get(j) {
                Some(Some(r)) if r.sor == ep.sor => return Err(MstError::SorConflict),
                _ => {}
            }
            j += 1;
        }
        let pbn = stream_pbn(req.pixel_clock_khz, req.bpp, rate, lanes, fec);
        let alloc = staged.allocate(ep.id, pbn)?;
        let assign = RouteAssignment {
            head: req.head,
            endpoint: ep.id,
            sor: ep.sor,
            vcpi: alloc.vcpi,
            slot_start: alloc.start,
            slot_len: alloc.len,
        };
        match plan.routes.get_mut(plan.len) {
            Some(s) => *s = Some(assign),
            None => return Err(MstError::TooManyHeads),
        }
        plan.len += 1;
        i += 1;
    }
    *table = staged;
    Ok(plan)
}

/// Release every allocation belonging to a hot-unplugged endpoint/SOR set.
/// Returns the freed VCPI ids (bounded scan, no heap).
pub fn release_endpoint(table: &mut VcpiTable, endpoint: u8, freed: &mut [u8]) -> usize {
    let mut n = 0;
    // Collect first (immutable scan), then free.
    let mut ids = [0u8; MAX_VCPI_ALLOCS];
    let mut m = 0;
    let mut i = 0;
    while i < table.alloc_len {
        match table.allocs.get(i) {
            Some(Some(a)) if a.endpoint == endpoint => {
                if m < MAX_VCPI_ALLOCS
                    && let Some(s) = ids.get_mut(m)
                {
                    *s = a.vcpi;
                    m += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    let mut k = 0;
    while k < m {
        let id = match ids.get(k) {
            Some(&v) => v,
            None => break,
        };
        if table.free(id).is_ok() {
            if n < freed.len()
                && let Some(s) = freed.get_mut(n)
            {
                *s = id;
                n += 1;
            }
        }
        k += 1;
    }
    n
}

/// Stable byte encoding of a route plan for determinism checks.
pub fn encode_plan(plan: &RoutePlan, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < plan.len {
        let r = match plan.routes.get(i) {
            Some(Some(r)) => *r,
            _ => break,
        };
        pos = push_u32(out, pos, r.head as u32);
        pos = push_u32(out, pos, r.endpoint as u32);
        pos = push_u32(out, pos, r.sor as u32);
        pos = push_u32(
            out,
            pos,
            ((r.vcpi as u32) << 16) | ((r.slot_start as u32) << 8) | (r.slot_len as u32),
        );
        i += 1;
    }
    pos
}

fn push_u32(out: &mut [u8], pos: usize, v: u32) -> usize {
    if pos.saturating_add(4) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos + 4) {
        Some(slot) => {
            let b = v.to_le_bytes();
            slot[0] = b[0];
            slot[1] = b[1];
            slot[2] = b[2];
            slot[3] = b[3];
            pos + 4
        }
        None => pos,
    }
}

#[cfg(test)]
#[path = "mst_topology_model/tests.rs"]
mod tests;
