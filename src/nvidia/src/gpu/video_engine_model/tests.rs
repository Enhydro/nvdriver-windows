use super::*;
use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::submit_model::WddmEngineType;

const ALL_ARCHES: [ArchFamily; 11] = [
    ArchFamily::Maxwell1,
    ArchFamily::Maxwell2,
    ArchFamily::Pascal,
    ArchFamily::Volta,
    ArchFamily::Turing,
    ArchFamily::Ampere,
    ArchFamily::Hopper,
    ArchFamily::Ada,
    ArchFamily::Blackwell1,
    ArchFamily::Blackwell2,
    ArchFamily::Rubin,
];

fn has(caps: VideoEngineCaps, kind: VideoEngineKind, codec: VideoCodec) -> bool {
    caps.supports_codec(kind, codec)
}

#[test]
fn capability_matrix_covers_every_family_within_header_bounds() {
    // [V] Every family has a row; counts stay within the NV2080 header
    // enumeration maxima (NVENC_SIZE=4, NVDEC_SIZE=8, OFA_SIZE=2).
    for arch in ALL_ARCHES {
        let caps = caps_for(arch);
        assert_eq!(caps.arch, arch);
        assert!(u32::from(caps.nvenc_count) <= NV2080_ENGINE_TYPE_NVENC_SIZE);
        assert!(u32::from(caps.nvdec_count) <= NV2080_ENGINE_TYPE_NVDEC_SIZE);
        assert!(u32::from(caps.ofa_count) <= NV2080_ENGINE_TYPE_OFA_SIZE);
    }
    let maxwell = caps_for(ArchFamily::Maxwell1);
    assert!(has(maxwell, VideoEngineKind::Encode, VideoCodec::H264));
    assert!(!has(maxwell, VideoEngineKind::Encode, VideoCodec::Hevc));
    assert!(!has(maxwell, VideoEngineKind::Decode, VideoCodec::Hevc));
    assert_eq!(maxwell.ofa_count, 0);

    let pascal = caps_for(ArchFamily::Pascal);
    assert!(has(pascal, VideoEngineKind::Encode, VideoCodec::Hevc));
    assert!(!has(pascal, VideoEngineKind::Encode, VideoCodec::Av1));

    let turing = caps_for(ArchFamily::Turing);
    assert!(has(turing, VideoEngineKind::Encode, VideoCodec::Vp9));
    assert!(turing.ofa_count > 0);

    let ampere = caps_for(ArchFamily::Ampere);
    assert!(has(ampere, VideoEngineKind::Encode, VideoCodec::Av1));
    assert!(has(ampere, VideoEngineKind::Decode, VideoCodec::Av1));
    assert_eq!(ampere.nvenc_count, 2);

    let ada = caps_for(ArchFamily::Ada);
    assert!(has(ada, VideoEngineKind::Encode, VideoCodec::Av1));
    assert_eq!(ada.ofa_count, 1);

    // Rubin is explicitly unknown: zeroed row, no sessions advertised.
    let rubin = caps_for(ArchFamily::Rubin);
    assert_eq!(rubin.nvenc_count, 0);
    assert_eq!(max_sessions(ArchFamily::Rubin, VideoEngineKind::Encode), 0);
}

#[test]
fn nvenc_sessions_are_unlimited_not_consumer_capped() {
    // [V] Unlock parity: every arch with NVENC advertises 0xFFFF, matching
    // rmapi::controls, and the tracker accepts far more than 3/5/8 sessions.
    assert_eq!(
        NVENC_SESSIONS_UNLIMITED,
        crate::rmapi::controls::NVENC_SESSIONS_UNLIMITED
    );
    for arch in ALL_ARCHES {
        let expected = if caps_for(arch).nvenc_count > 0 {
            NVENC_SESSIONS_UNLIMITED
        } else {
            0
        };
        assert_eq!(max_sessions(arch, VideoEngineKind::Encode), expected);
    }
    let caps = caps_for(ArchFamily::Ada);
    let mut table = VideoSessionTable::new();
    for _ in 0..16 {
        assert!(table
            .allocate(caps, VideoEngineKind::Encode, 0, Some(VideoCodec::Av1),)
            .is_ok());
    }
    assert_eq!(table.active_count(Some(VideoEngineKind::Encode)), 16);
}

#[test]
fn engine_type_2080_mapping_matches_open_header_macros() {
    // [V] NVENC instances 0..3 map to 0x1b, 0x1c, 0x1d, 0x3f (non-contiguous).
    assert_eq!(nvenc_engine_type(0), Some(0x1b));
    assert_eq!(nvenc_engine_type(1), Some(0x1c));
    assert_eq!(nvenc_engine_type(2), Some(0x1d));
    assert_eq!(nvenc_engine_type(3), Some(0x3f));
    assert_eq!(nvenc_engine_type(4), None);
    assert_eq!(nvdec_engine_type(0), Some(0x13));
    assert_eq!(nvdec_engine_type(7), Some(0x1a));
    assert_eq!(nvdec_engine_type(8), None);
    assert_eq!(ofa_engine_type(0), Some(0x33));
    assert_eq!(ofa_engine_type(1), Some(0x3e));
    assert_eq!(ofa_engine_type(2), None);
}

#[test]
fn class_ids_only_where_header_established() {
    // [V] Established rows resolve; unverified rows return None.
    assert_eq!(
        class_id(ArchFamily::Maxwell1, VideoEngineKind::Decode, 0),
        Some(0xb0b0)
    );
    assert_eq!(
        class_id(ArchFamily::Pascal, VideoEngineKind::Encode, 0),
        Some(0xc0b7)
    );
    assert_eq!(
        class_id(ArchFamily::Pascal, VideoEngineKind::Decode, 0),
        None,
        "no Pascal decoder class header in the open export"
    );
    assert_eq!(
        class_id(ArchFamily::Volta, VideoEngineKind::Decode, 0),
        Some(0xc1b0)
    );
    assert_eq!(
        class_id(ArchFamily::Turing, VideoEngineKind::Encode, 0),
        Some(0xc2b7)
    );
    assert_eq!(
        class_id(ArchFamily::Ampere, VideoEngineKind::Ofa, 0),
        Some(0xc6fa)
    );
    assert_eq!(
        class_id(ArchFamily::Ada, VideoEngineKind::Encode, 0),
        Some(0xc7b7)
    );
    assert_eq!(
        class_id(ArchFamily::Hopper, VideoEngineKind::Encode, 0),
        Some(0xc9b7)
    );
    // GB100 (Blackwell1): decoder/OFA pinned by __gb100_ header guards;
    // encoder has no clcdb7.h in the open export.
    assert_eq!(
        class_id(ArchFamily::Blackwell1, VideoEngineKind::Decode, 0),
        Some(0xcdb0)
    );
    assert_eq!(
        class_id(ArchFamily::Blackwell1, VideoEngineKind::Ofa, 0),
        Some(0xcdfa)
    );
    assert_eq!(
        class_id(ArchFamily::Blackwell1, VideoEngineKind::Encode, 0),
        None
    );
    assert_eq!(
        class_id(ArchFamily::Blackwell2, VideoEngineKind::Decode, 0),
        None
    );
    assert_eq!(
        class_id(ArchFamily::Rubin, VideoEngineKind::Decode, 0),
        None
    );
    // Instance beyond the generation count has no class.
    assert_eq!(
        class_id(ArchFamily::Turing, VideoEngineKind::Encode, 1),
        None
    );
}

#[test]
fn allocator_validates_caps_codec_and_instance() {
    let mut table = VideoSessionTable::new();
    let ampere = caps_for(ArchFamily::Ampere);
    let maxwell = caps_for(ArchFamily::Maxwell1);
    assert!(table
        .allocate(ampere, VideoEngineKind::Decode, 0, Some(VideoCodec::Av1))
        .is_ok());
    assert_eq!(
        table.allocate(maxwell, VideoEngineKind::Decode, 0, Some(VideoCodec::Av1)),
        Err(VideoSessionError::UnsupportedCodec)
    );
    assert_eq!(
        table.allocate(maxwell, VideoEngineKind::Decode, 0, None),
        Err(VideoSessionError::UnsupportedCodec)
    );
    assert_eq!(
        table.allocate(maxwell, VideoEngineKind::Ofa, 0, None),
        Err(VideoSessionError::UnsupportedEngine)
    );
    assert_eq!(
        table.allocate(ampere, VideoEngineKind::Ofa, 0, Some(VideoCodec::Av1)),
        Err(VideoSessionError::UnsupportedCodec)
    );
    assert_eq!(
        table.allocate(ampere, VideoEngineKind::Encode, 2, Some(VideoCodec::H264)),
        Err(VideoSessionError::InvalidInstance)
    );
    assert_eq!(
        table.allocate(
            caps_for(ArchFamily::Rubin),
            VideoEngineKind::Encode,
            0,
            Some(VideoCodec::H264)
        ),
        Err(VideoSessionError::UnsupportedEngine)
    );
}

#[test]
fn submit_complete_destroy_lifecycle_and_seam() {
    let caps = caps_for(ArchFamily::Ampere);
    let mut table = VideoSessionTable::new();
    let decode = table
        .allocate(caps, VideoEngineKind::Decode, 0, Some(VideoCodec::Hevc))
        .unwrap();
    let encode = table
        .allocate(caps, VideoEngineKind::Encode, 1, Some(VideoCodec::Av1))
        .unwrap();
    assert_eq!(table.outstanding(decode), Some(0));
    assert_eq!(
        table.submit(decode, 0),
        Err(VideoSessionError::InvalidArgument)
    );

    let receipt = table.submit(decode, 64).unwrap();
    assert_eq!(receipt.session_id, decode);
    assert_eq!(receipt.seq, 1);
    assert_eq!(receipt.engine_type_2080, NV2080_ENGINE_TYPE_NVDEC0);
    assert_eq!(receipt.wddm_engine_type, Some(WddmEngineType::VideoDecode));
    assert_eq!(
        receipt
            .wddm_engine_type
            .map(|kind| kind.verified_wdk_code()),
        Some(Some(2))
    );

    let enc_receipt = table.submit(encode, 32).unwrap();
    assert_eq!(enc_receipt.engine_type_2080, NV2080_ENGINE_TYPE_NVENC1);
    assert_eq!(
        enc_receipt
            .wddm_engine_type
            .map(|kind| kind.verified_wdk_code()),
        Some(Some(3))
    );

    // OFA has no verified numeric WDDM code.
    let ofa = table.allocate(caps, VideoEngineKind::Ofa, 0, None).unwrap();
    let ofa_receipt = table.submit(ofa, 16).unwrap();
    assert_eq!(ofa_receipt.engine_type_2080, NV2080_ENGINE_TYPE_OFA0);
    assert_eq!(ofa_receipt.wddm_engine_type, None);

    // Busy sessions cannot be destroyed; completions are in-order only.
    assert_eq!(table.destroy(decode), Err(VideoSessionError::Busy));
    let second = table.submit(decode, 64).unwrap();
    assert_eq!(second.seq, 2);
    assert_eq!(
        table.complete(decode, 2),
        Err(VideoSessionError::OutOfOrderCompletion)
    );
    assert_eq!(table.outstanding(decode), Some(2));
    assert_eq!(table.complete(decode, 1), Ok(()));
    assert_eq!(table.complete(decode, 2), Ok(()));
    assert_eq!(
        table.complete(decode, 3),
        Err(VideoSessionError::NoOutstandingWork)
    );

    assert_eq!(table.destroy(decode), Ok(()));
    assert_eq!(
        table.destroy(decode),
        Err(VideoSessionError::UnknownSession),
        "destroyed IDs stay unknown (stale ID fails closed)"
    );
    assert_eq!(table.outstanding(decode), None);
    assert_eq!(table.active_count(None), 2);
}

#[test]
fn table_fills_at_capacity_and_reset_frees_all() {
    let caps = caps_for(ArchFamily::Ampere);
    let mut table = VideoSessionTable::new();
    for _ in 0..MAX_VIDEO_SESSION_SLOTS {
        assert!(table
            .allocate(caps, VideoEngineKind::Encode, 0, Some(VideoCodec::H264))
            .is_ok());
    }
    assert_eq!(
        table.allocate(caps, VideoEngineKind::Encode, 0, Some(VideoCodec::H264)),
        Err(VideoSessionError::TableFull)
    );
    assert_eq!(table.reset(), MAX_VIDEO_SESSION_SLOTS);
    assert_eq!(table.active_count(None), 0);
    // IDs keep increasing after reset (no reuse of freed IDs).
    let id = table
        .allocate(caps, VideoEngineKind::Encode, 0, Some(VideoCodec::H264))
        .unwrap();
    assert_eq!(id, (MAX_VIDEO_SESSION_SLOTS + 1) as u32);
}

#[test]
fn deterministic_ids_and_receipts() {
    // [V] Identical operation sequences produce identical IDs/receipts.
    fn run() -> (u32, SubmitReceipt) {
        let caps = caps_for(ArchFamily::Hopper);
        let mut table = VideoSessionTable::new();
        let id = table
            .allocate(caps, VideoEngineKind::Decode, 0, Some(VideoCodec::Av1))
            .unwrap();
        let receipt = table.submit(id, 128).unwrap();
        (id, receipt)
    }
    let (id_a, receipt_a) = run();
    let (id_b, receipt_b) = run();
    assert_eq!(id_a, id_b);
    assert_eq!(receipt_a, receipt_b);
    assert_eq!(receipt_a.seq, 1);
}
