use super::constants::{ASSIGN_SOR_AUDIO_DEFAULT, MAX_SORS, SOR_TYPE_PRIMARY, SOR_TYPE_SINGLE};

/// Optional planner switches (G5-3c, additive). Defaults preserve the
/// pre-existing plan byte-for-byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SequenceOptions {
    /// Emit the serializer-path MAIN_LINK_POWER_DOWN/UP bracket.
    /// **Non-default for new wiring**: under GSP-RM, nouveau trains via
    /// DP_CTRL only with no MAIN_LINK_CTRL call (`r535_dp_train_target`),
    /// i.e. RM powers the transmitter inside DP_CTRL (OQ-2). Default
    /// `true` only pins the historical serializer-derived plan; KMD
    /// wiring for gate 5a should pass `false`.
    pub serializer_main_link_power: bool,
}

impl SequenceOptions {
    pub const DEFAULT: Self = Self {
        serializer_main_link_power: true,
    };
    /// GSP-RM path per OQ-2: no explicit main-link power bracket.
    pub const GSP_RM: Self = Self {
        serializer_main_link_power: false,
    };
}

pub(super) fn put_u32(out: &mut [u8], off: usize, v: u32) {
    if let Some(s) = out.get_mut(off..off.saturating_add(4)) {
        s.copy_from_slice(&v.to_le_bytes());
    }
}

pub(super) fn put_u8(out: &mut [u8], off: usize, v: u8) {
    if let Some(s) = out.get_mut(off) {
        *s = v;
    }
}

pub(super) fn get_u32(b: &[u8], off: usize) -> u32 {
    match b.get(off..off.saturating_add(4)) {
        Some(s) => match <[u8; 4]>::try_from(s) {
            Ok(a) => u32::from_le_bytes(a),
            Err(_) => 0,
        },
        _ => 0,
    }
}

/// `NV0073_CTRL_DFP_ASSIGN_SOR_PARAMS` (`ctrl0073dfp.h:608-619`), 80 B.
/// Offsets gcc-verified: sub 0, displayId 4, sorExcludeMask 8 (u8),
/// slaveDisplayId 12, forceSublinkConfig 16, bIs2Head1Or 20 (NvBool),
/// sorAssignList 24, sorAssignListWithTag 40, reservedSorMask 72 (u8),
/// flags 76. Mutating; output lists are RM-filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DfpAssignSorParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub sor_exclude_mask: u8,
    pub slave_display_id: u32,
    pub force_sublink_config: u32,
    pub is_2head_1or: bool,
    pub flags: u32,
}

impl DfpAssignSorParams {
    pub const SIZE: usize = 80;
    pub const fn new(display_id: u32) -> Self {
        Self {
            subdevice: 0,
            display_id,
            sor_exclude_mask: 0,
            slave_display_id: 0,
            force_sublink_config: 0,
            is_2head_1or: false,
            flags: ASSIGN_SOR_AUDIO_DEFAULT,
        }
    }
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u8(out, 8, self.sor_exclude_mask);
        put_u32(out, 12, self.slave_display_id);
        put_u32(out, 16, self.force_sublink_config);
        put_u8(out, 20, u8::from(self.is_2head_1or));
        put_u32(out, 76, self.flags);
    }
    /// Assigned SOR display masks from `sorAssignList` (offset 24).
    pub fn assigned_masks(bytes: &[u8]) -> [u32; MAX_SORS] {
        let mut m = [0u32; MAX_SORS];
        let mut i = 0;
        while i < MAX_SORS {
            if let Some(slot) = m.get_mut(i) {
                *slot = get_u32(bytes, 24 + i * 4);
            }
            i += 1;
        }
        m
    }
    /// Tagged readback `(displayMask, sorType)` per SOR index from
    /// `sorAssignListWithTag` (offset 40, 8 B entries, `ctrl0073dfp.h:529-539`).
    pub fn tagged_assignments(bytes: &[u8]) -> [(u32, u32); MAX_SORS] {
        let mut out = [(0u32, 0u32); MAX_SORS];
        let mut i = 0;
        while i < MAX_SORS {
            if let Some(slot) = out.get_mut(i) {
                *slot = (get_u32(bytes, 40 + i * 8), get_u32(bytes, 40 + i * 8 + 4));
            }
            i += 1;
        }
        out
    }
    /// True iff any assigned mask carries `display_id`'s bit.
    pub fn covers_display(bytes: &[u8], display_id: u32) -> bool {
        if display_id == 0 {
            return false;
        }
        let mut i = 0;
        while i < MAX_SORS {
            if get_u32(bytes, 24 + i * 4) & display_id != 0 {
                return true;
            }
            i += 1;
        }
        false
    }
}

/// Why ASSIGN_SOR readback could not be turned into a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignRouteError {
    /// No tagged entry carries this displayId bit.
    DisplayNotAssigned,
    /// A matching entry exists but is neither SINGLE nor PRIMARY.
    NoSingleOrPrimarySor,
}

/// SOR index assigned to `display_id` from the tagged ASSIGN_SOR readback
/// (X8 glue). Prefers a SINGLE SOR, else the 2H1OR PRIMARY entry.
pub fn assigned_sor_index(bytes: &[u8], display_id: u32) -> Result<u32, AssignRouteError> {
    if display_id == 0 {
        return Err(AssignRouteError::DisplayNotAssigned);
    }
    let tagged = DfpAssignSorParams::tagged_assignments(bytes);
    let mut primary: Option<u32> = None;
    for (i, &(mask, ty)) in tagged.iter().enumerate() {
        if mask & display_id == 0 {
            continue;
        }
        if ty == SOR_TYPE_SINGLE {
            return Ok(i as u32);
        }
        if ty == SOR_TYPE_PRIMARY && primary.is_none() {
            primary = Some(i as u32);
        }
    }
    match primary {
        Some(i) => Ok(i),
        None => {
            if tagged.iter().any(|&(m, _)| m & display_id != 0) {
                Err(AssignRouteError::NoSingleOrPrimarySor)
            } else {
                Err(AssignRouteError::DisplayNotAssigned)
            }
        }
    }
}

/// DP protocol for an assigned SOR's link, mirroring nouveau
/// (`dispnv50/disp.c`: `(link & 1) ? DP_A : DP_B`, link in {1,2}):
/// link 1 -> A, link 2 -> B.
pub fn dp_protocol_from_sor_link(link: u32) -> crate::gpu::display::evo_method_stream::DpProtocol {
    use crate::gpu::display::evo_method_stream::DpProtocol;
    if link & 1 != 0 {
        DpProtocol::A
    } else {
        DpProtocol::B
    }
}

/// `dpLink` field (0=A, 1=B, `ctrl0073dp.h:1438`) for CONFIG_STREAM.
pub const fn dp_link_b_from_sor_link(link: u32) -> bool {
    link & 1 == 0
}

/// X8 glue: turn an ASSIGN_SOR readback into `(route.sor, route.protocol)`
/// for `evo_method_stream::Route`. `sor_links[i]` is SOR i's DP link
/// (1 or 2) from the caller's OR readback (DCB/OR_GET_INFO); the SOR
/// index itself comes from the tagged readback.
pub fn route_sor_and_protocol(
    bytes: &[u8],
    display_id: u32,
    sor_links: &[u32; MAX_SORS],
) -> Result<(u8, crate::gpu::display::evo_method_stream::DpProtocol), AssignRouteError> {
    let sor = assigned_sor_index(bytes, display_id)?;
    let link = match sor_links.get(sor as usize) {
        Some(l) => *l,
        None => return Err(AssignRouteError::DisplayNotAssigned),
    };
    Ok((sor as u8, dp_protocol_from_sor_link(link)))
}
