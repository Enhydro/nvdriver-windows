use super::config::ModesetConfig;
use super::types::TARGET_WIDTH;
use crate::gpu::display::dp_link_model::LinkRate;
use crate::gpu::display::dp_train_sequence::TrainConfig;
use crate::gpu::display::evo_channel_model::IsoCtxDma;
use crate::gpu::display::evo_channel_model::NotifierCtxDma;
use crate::gpu::display::evo_core::DpRate;
use crate::gpu::display::evo_core::Generation;
use crate::gpu::display::evo_core::TrainedDpLink;
use crate::gpu::display::evo_method_stream;
use crate::gpu::display::evo_method_stream::FirstModeset as StreamFirstModeset;
use crate::gpu::display::evo_method_stream::NotifierSlot as StreamNotifier;
use crate::gpu::display::evo_method_stream::Route;
use crate::gpu::display::evo_method_stream::WindowOwnership;
use crate::gpu::display::present_model::PresentFormat;

/// Build the legacy rehearsal's first-modeset batches with the canonical G5-2
/// C67D/C67E encoder. The descriptors are deterministic rehearsal fixtures;
/// they are not RM allocations and must not be used by the WDDM path.
pub fn encode_rehearsal_method_stream(
    cfg: &ModesetConfig,
    trained: TrainConfig,
    edid: &[u8],
    surface_address: u64,
    owner: &mut [u32],
    core: &mut [u32],
    window: &mut [u32],
) -> Result<usize, evo_method_stream::BuildError> {
    if cfg.generation != Generation::Ampere || cfg.bpp != 24 {
        return Err(evo_method_stream::BuildError::InvalidRoute);
    }
    let rate = match trained.rate {
        LinkRate::Rbr => DpRate::Rbr,
        LinkRate::Hbr2 => DpRate::Hbr2,
        LinkRate::Hbr3 => DpRate::Hbr3,
        LinkRate::Hbr => return Err(evo_method_stream::BuildError::InvalidRoute),
    };
    let protocol = match cfg.sor_protocol {
        8 => evo_method_stream::DpProtocol::A,
        9 => evo_method_stream::DpProtocol::B,
        _ => return Err(evo_method_stream::BuildError::InvalidRoute),
    };
    let head = u8::try_from(cfg.head).map_err(|_| evo_method_stream::BuildError::InvalidRoute)?;
    let surface_dma = IsoCtxDma::whole_vram(cfg.context_dma_iso, 0x1_0000_0000)
        .ok_or(evo_method_stream::BuildError::InvalidSurface)?;
    let offset = surface_address
        .checked_sub(cfg.context_dma_base)
        .ok_or(evo_method_stream::BuildError::InvalidSurface)?;
    let surface = crate::gpu::display::present_model::program_iso_params(
        cfg.context_dma_iso,
        offset,
        cfg.surface_pitch_bytes,
        TARGET_WIDTH as u16,
        PresentFormat::X8R8G8B8,
    )
    .map_err(|_| evo_method_stream::BuildError::InvalidSurface)?;
    let core_dma = NotifierCtxDma::for_slot(0x1001, 0x20_0000, 0)
        .ok_or(evo_method_stream::BuildError::InvalidNotifier)?;
    let window_dma = NotifierCtxDma::for_slot(0x1002, 0x20_1000, 0)
        .ok_or(evo_method_stream::BuildError::InvalidNotifier)?;
    let request = StreamFirstModeset {
        route: Route {
            display_id: cfg.display_id,
            head,
            sor: cfg.sor,
            window: cfg.window,
            protocol,
            window_ownership: WindowOwnership::Unassigned,
        },
        trained_link: TrainedDpLink {
            rate,
            lanes: trained.lanes,
        },
        surface,
        surface_dma,
        core_notifier: StreamNotifier {
            dma: core_dma,
            record_index: 0,
        },
        window_notifier: StreamNotifier {
            dma: window_dma,
            record_index: 0,
        },
    };
    evo_method_stream::encode_1080p60(&request, edid, owner, core, window)
}

/// FNV-1a over little-endian method dwords. The legacy trace records these
/// hashes so its digest detects method payload changes as well as step changes.
pub(super) fn method_dwords_digest(words: &[u32]) -> u32 {
    words
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .fold(0x811c_9dc5u32, |hash, byte| {
            (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
        })
}

pub(super) const fn lane_mask(lanes: u8) -> u8 {
    match lanes {
        4 => 0x0f,
        2 => 0x03,
        _ => 0x01,
    }
}
