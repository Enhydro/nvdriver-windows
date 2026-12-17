//! Tests for `hdmi_audio_model` (`[A]` hand-built vectors, no VM/H).
use super::super::color_cursor_model::{
    validate_hdr_metadata_blob_for_sink, SinkHdrSupport as ColorSinkHdrSupport,
};
use super::super::edid::EdidError;
use super::super::hdr_static_model::{
    decode_edid_hdr_info, decode_hdr_static_metadata_block, ColorimetryInfo, HdrStaticError,
    HdrStaticInfo, SinkHdrInfo,
};
use super::*;

fn avi_1080p() -> AviParams {
    // [A] 1080p60: CTA VIC 16, RGB, 16:9, limited range, BT.709.
    AviParams {
        vic: 16,
        ycbcr420: false,
        colorspace: AviColorspace::Rgb,
        aspect_16_9: true,
        full_range: false,
        colorimetry_709: true,
        pixel_repeat: 0,
    }
}

#[test]
fn avi_vic16_bytes_and_checksum() {
    let p = pack_infoframe(INFOFRAME_AVI, 2, &[0u8; 13]).unwrap();
    assert_eq!(p.len, 17);
    assert!(verify_infoframe(&p));
    let a = encode_avi(&avi_1080p()).unwrap();
    assert_eq!(a.len, 17);
    // HB: type/version/length.
    assert_eq!(a.bytes[0], INFOFRAME_AVI);
    assert_eq!(a.bytes[1], 2);
    assert_eq!(a.bytes[2], 13);
    // DB3 (index 6) carries the VIC.
    assert_eq!(a.bytes[6], 16);
    assert!(verify_infoframe(&a));
    // Corrupted payload fails verification, never panics.
    let mut bad = a;
    bad.bytes[6] = bad.bytes[6].wrapping_add(1);
    assert!(!verify_infoframe(&bad));
    assert!(verify_infoframe(&pack_infoframe(0x82, 2, &[]).unwrap()));
    assert_eq!(
        encode_avi(&AviParams {
            vic: 0,
            ..avi_1080p()
        }),
        Err(InfoFrameError::BadVic)
    );
}

#[test]
fn audio_2ch_pcm48() {
    // [A] 2ch LPCM 48 kHz/16-bit, CA 0x00.
    let p = AudioParams {
        channels: 2,
        coding: AudioCoding::Pcm,
        sample_freq_code: 3,
        sample_size_code: 1,
        channel_allocation: 0x00,
    };
    let a = encode_audio(&p).unwrap();
    assert_eq!(a.len, 14);
    assert_eq!(a.bytes[4], (1 << 4) | 1);
    assert_eq!(a.bytes[5], (3 << 2) | 1);
    assert_eq!(a.bytes[7], 0x00);
    assert!(verify_infoframe(&a));
    assert_eq!(
        encode_audio(&AudioParams { channels: 0, ..p }),
        Err(InfoFrameError::BadPayload)
    );
    assert_eq!(
        encode_audio(&AudioParams {
            sample_freq_code: 9,
            ..p
        }),
        Err(InfoFrameError::BadPayload)
    );
}

#[test]
fn vsif_and_drm() {
    let v = encode_vsif(&VsifParams { hdmi_vic: 0 }).unwrap();
    assert_eq!(&v.bytes[4..7], &HDMI_OUI);
    assert!(verify_infoframe(&v));
    let v2 = encode_vsif(&VsifParams { hdmi_vic: 16 }).unwrap();
    assert_eq!(v2.bytes[8], 16);
    assert!(verify_infoframe(&v2));
    let d = encode_drm(&DrmParams {
        eotf: 2,
        metadata_type: 0,
        primaries: [34000, 16000, 13250, 34500, 7500, 3000],
        white_point: [15635, 16450],
        max_luminance: 1000,
        min_luminance: 1,
    })
    .unwrap();
    assert_eq!(d.len, 30);
    assert_eq!(d.bytes[4], 2);
    assert!(verify_infoframe(&d));
    let mut bad_prim = [60000, 0, 0, 0, 0, 0];
    bad_prim[0] = 60000;
    assert!(encode_drm(&DrmParams {
        eotf: 0,
        metadata_type: 0,
        primaries: bad_prim,
        white_point: [0, 0],
        max_luminance: 0,
        min_luminance: 0,
    })
    .is_err());
    assert!(pack_infoframe(0x87, 1, &[0u8; 28]).is_err());
}

#[test]
fn eld_round_trip() {
    // [A] SADs from the CTA audio-block layout: LPCM 2ch + AC-3 6ch.
    let payload = [0x09, 0x07, 0x01, 0x15, 0x07, 0x00];
    let mut sads = [ShortAudioDesc {
        format_code: 0,
        max_channels: 0,
        freq_bitmap: 0,
        detail: 0,
    }; ELD_MAX_SADS];
    let n = parse_sads(&payload, &mut sads);
    assert_eq!(n, 2);
    assert_eq!(sads[0].format_code, 1);
    assert_eq!(sads[0].max_channels, 2);
    assert!(sads[0].is_lpcm());
    assert_eq!(sads[1].format_code, 2);
    assert_eq!(sads[1].max_channels, 6);
    // CONTENT_PROTECTION_SPEC E1: this driver enables no HDCP link,
    // so the ELD must not assert support_hdcp; for_kmd hard-forces false.
    let inputs = EldInputs::for_kmd(3, EldConnector::DisplayPort, false, 0x00000f, n);
    assert_eq!(
        inputs,
        EldInputs {
            cea_edid_ver: 3,
            connector: EldConnector::DisplayPort,
            support_hdcp: false,
            support_ai: false,
            speaker_bitmap24: 0x00000f,
            sad_count: n,
        }
    );
    let mut eld = EldBuffer {
        bytes: [0u8; ELD_BUFFER_SIZE],
        len: 0,
    };
    let len = encode_eld(&inputs, &sads, b"TEST-MON", &mut eld).unwrap();
    assert_eq!(len % 4, 0);
    assert!(len <= ELD_BUFFER_SIZE);
    // Header byte 3 bit 3 is support_hdcp; stays clear with honest input.
    assert_eq!(eld.bytes[3] & 0x08, 0, "KMD ELD must never claim HDCP");
    let summary = decode_eld_summary(&eld.bytes[..len]).unwrap();
    assert_eq!(summary.version, ELD_VERSION);
    assert_eq!(summary.sad_count as usize, n);
    assert_eq!(summary.speaker_bitmap24, 0x00000f);
    assert_eq!(summary.name_len, 8);
    // Truncated and over-count inputs fail closed.
    assert!(decode_eld_summary(&eld.bytes[..10]).is_err());
    assert_eq!(
        encode_eld(
            &EldInputs {
                sad_count: 99,
                ..inputs
            },
            &sads,
            b"X",
            &mut eld
        ),
        Err(InfoFrameError::BadPayload)
    );
    // Name longer than capacity truncates, never panics.
    let long = [b'A'; 64];
    assert!(encode_eld(&inputs, &sads, &long, &mut eld).is_ok());
}

fn assert_kmd_eld_never_claims_hdcp(
    cea_edid_ver: u8,
    connector: EldConnector,
    support_ai: bool,
    bitmap: u32,
) {
    let sads = [ShortAudioDesc {
        format_code: 1,
        max_channels: 2,
        freq_bitmap: 0x07,
        detail: 0x01,
    }];
    let mut eld = EldBuffer {
        bytes: [0u8; ELD_BUFFER_SIZE],
        len: 0,
    };
    let inputs = EldInputs::for_kmd(cea_edid_ver, connector, support_ai, bitmap, 1);
    assert!(!inputs.support_hdcp);
    assert_eq!(inputs.cea_edid_ver, cea_edid_ver);
    assert_eq!(inputs.connector, connector);
    assert_eq!(inputs.support_ai, support_ai);
    assert_eq!(inputs.speaker_bitmap24, bitmap);
    assert_eq!(inputs.sad_count, 1);
    let len = encode_eld(&inputs, &sads, b"KMD", &mut eld).unwrap();
    assert!((4..=ELD_BUFFER_SIZE).contains(&len));
    assert_eq!(
        eld.bytes[3] & 0x08,
        0,
        "ELD support_hdcp bit must stay clear for ver={cea_edid_ver} {connector:?} ai={support_ai} bitmap={bitmap:#x}"
    );
    let want_conn = match connector {
        EldConnector::Hdmi => 0,
        EldConnector::DisplayPort => 1,
    };
    assert_eq!(eld.bytes[3] & 0x01, want_conn);
    assert_eq!((eld.bytes[3] >> 2) & 0x01, u8::from(support_ai));
}

#[test]
fn eld_kmd_constructor_forces_support_hdcp_false_bit3_clear() {
    // [A]/[V] Content-protection spec Step 4 / rule E1: the KMD-side
    // constructor has no way to set `support_hdcp = true`, and every
    // encoded ELD header keeps bit 3 clear for all inputs. Bits 0
    // (connector) and 2 (support_ai) are still encoded from the inputs,
    // so this is not passing vacuously.
    let mut ver = 0u16;
    while ver <= u8::MAX as u16 {
        for connector in [EldConnector::Hdmi, EldConnector::DisplayPort] {
            for support_ai in [false, true] {
                for bitmap in [0u32, 0x0000_000f, 0x00ff_ffff] {
                    assert_kmd_eld_never_claims_hdcp(ver as u8, connector, support_ai, bitmap);
                }
            }
        }
        ver += 1;
    }
}

#[test]
fn wi11_eld_hdcp_forced_off_even_from_raw_inputs_and_sad_honesty() {
    // [A]/[V] WI-11 / CONTENT_PROTECTION_SPEC E1: even a raw literal with
    // support_hdcp:true never sets header byte 3 bit 3 (clamp at encode).
    let sads = [ShortAudioDesc {
        format_code: 1,
        max_channels: 2,
        freq_bitmap: 0x07,
        detail: 0x01,
    }];
    let mut eld = EldBuffer {
        bytes: [0xAA; ELD_BUFFER_SIZE],
        len: 0,
    };
    let raw_true = EldInputs {
        cea_edid_ver: 3,
        connector: EldConnector::Hdmi,
        support_hdcp: true,
        support_ai: false,
        speaker_bitmap24: 0x0000_000f,
        sad_count: 1,
    };
    assert_eq!(encode_eld(&raw_true, &sads, b"X", &mut eld), Ok(28));
    assert_eq!(
        eld.bytes[3] & 0x08,
        0,
        "raw support_hdcp:true must be clamped"
    );
    assert!(eld.bytes.len() >= 28);

    // SAD honesty (E2): no declared CTA audio block -> empty SAD list; the
    // encoder never invents descriptors. parse_sads over empty payload = 0.
    let mut parsed = [ShortAudioDesc {
        format_code: 0,
        max_channels: 0,
        freq_bitmap: 0,
        detail: 0,
    }; ELD_MAX_SADS];
    assert_eq!(parse_sads(&[], &mut parsed), 0);
    let no_sads = EldInputs::for_kmd(3, EldConnector::DisplayPort, false, 0, 0);
    assert_eq!(encode_eld(&no_sads, &[], b"", &mut eld), Ok(28));
    let sum = decode_eld_summary(&eld.bytes[..28]).unwrap();
    assert_eq!(sum.sad_count, 0);
    assert_eq!(eld.bytes[4], 0, "ELD SAD count byte must be zero");

    // Declared count > provided SAD slice and > ELD_MAX_SADS fail closed.
    let one_sad = EldInputs::for_kmd(3, EldConnector::Hdmi, false, 0, 1);
    assert_eq!(
        encode_eld(&one_sad, &[], b"", &mut eld),
        Err(InfoFrameError::BadPayload)
    );
    let too_many = EldInputs::for_kmd(3, EldConnector::Hdmi, false, 0, ELD_MAX_SADS + 1);
    let many = [ShortAudioDesc {
        format_code: 1,
        max_channels: 2,
        freq_bitmap: 0x01,
        detail: 0,
    }; ELD_MAX_SADS + 1];
    assert_eq!(
        encode_eld(&too_many, &many, b"", &mut eld),
        Err(InfoFrameError::BadPayload)
    );
}

#[test]
fn wi11_infoframe_completeness_checksum_vic_length_and_drm_sink_gate() {
    use super::super::hdr_static_model::{ColorimetryInfo, HdrStaticInfo, SinkHdrInfo};
    let check = |p: &InfoPacket| {
        assert!(verify_infoframe(p), "checksum must verify");
        assert_eq!(usize::from(p.bytes[2]) + 4, p.len, "length byte matches");
        assert!(p.len >= 4 && p.len <= 32);
    };
    // AVI bounds: VIC 0 refused; pixel repeat 0..15 accepted, 16 refused.
    assert_eq!(
        encode_avi(&AviParams {
            vic: 0,
            ..avi_1080p()
        }),
        Err(InfoFrameError::BadVic)
    );
    for repeat in [0u8, 1, 15] {
        let a = encode_avi(&AviParams {
            pixel_repeat: repeat,
            ..avi_1080p()
        })
        .unwrap();
        check(&a);
        assert_eq!(a.bytes[0], INFOFRAME_AVI);
    }
    assert_eq!(
        encode_avi(&AviParams {
            pixel_repeat: 16,
            ..avi_1080p()
        }),
        Err(InfoFrameError::BadVic)
    );
    // Audio bounds: channels 1..=8, freq 0..=7, size 0..=3.
    for channels in [1u8, 2, 8] {
        let p = AudioParams {
            channels,
            coding: AudioCoding::Pcm,
            sample_freq_code: 3,
            sample_size_code: 1,
            channel_allocation: 0,
        };
        let pkt = encode_audio(&p).unwrap();
        check(&pkt);
        assert_eq!(pkt.bytes[0], INFOFRAME_AUDIO);
    }
    let base_audio = AudioParams {
        channels: 2,
        coding: AudioCoding::Pcm,
        sample_freq_code: 3,
        sample_size_code: 1,
        channel_allocation: 0,
    };
    for bad in [
        AudioParams {
            channels: 0,
            ..base_audio
        },
        AudioParams {
            channels: 9,
            ..base_audio
        },
        AudioParams {
            sample_freq_code: 8,
            ..base_audio
        },
        AudioParams {
            sample_size_code: 4,
            ..base_audio
        },
    ] {
        assert_eq!(encode_audio(&bad), Err(InfoFrameError::BadPayload));
    }
    // VSIF lengths and DRM length/checksum.
    for vic in [0u8, 1, 4, 255] {
        let v = encode_vsif(&VsifParams { hdmi_vic: vic }).unwrap();
        check(&v);
        assert_eq!(v.bytes[0], INFOFRAME_VENDOR);
    }
    let d = encode_drm(&drm_for_eotf(1)).unwrap();
    check(&d);
    assert_eq!(d.bytes[0], INFOFRAME_DRM);
    assert!(pack_infoframe(0x82, 2, &[0u8; 28]).is_err());

    // DRM InfoFrame sink gate consumes WI-3 facts: NONE fails closed with
    // UnsupportedBySink; HDR10-static + BT.2020 admits the frame.
    let sdr = SinkHdrInfo::NONE;
    let sdr_support = SinkHdrSupport {
        hdr10_static: sdr.supports_hdr10_static(),
    };
    assert_eq!(
        encode_drm_for_sink(&drm_for_eotf(1), sdr_support),
        Err(InfoFrameError::UnsupportedBySink)
    );
    let hdr = SinkHdrInfo {
        hdr_static: Some(HdrStaticInfo {
            eotf_pq: true,
            static_metadata_type1: true,
            ..HdrStaticInfo::NONE
        }),
        colorimetry: Some(ColorimetryInfo {
            bt2020_rgb: true,
            ..ColorimetryInfo::NONE
        }),
    };
    assert!(hdr.supports_hdr10_static() && hdr.supports_bt2020());
    let hdr_support = SinkHdrSupport {
        hdr10_static: hdr.supports_hdr10_static(),
    };
    let admitted = encode_drm_for_sink(&drm_for_eotf(1), hdr_support).unwrap();
    assert_eq!(admitted, d);
    check(&admitted);
}

#[test]
fn eddc_two_block_happy_path() {
    // [A] Two-block E-DDC read: segment write + 8x16B bursts per block.
    let mut r = EddcReader::new(2);
    let mut ops = 0u32;
    let mut segments = 0u32;
    let mut reads = 0u32;
    while let Some(op) = r.next_op() {
        match op {
            AuxOp::WriteSegment { .. } => segments += 1,
            AuxOp::ReadChunk { addr, len, .. } => {
                assert_eq!(addr, AUX_I2C_ADDR_EDDC);
                assert_eq!(len, AUX_BURST_LEN as u8);
                reads += 1;
            }
        }
        r.submit(op, AuxResult::Ack).unwrap();
        ops += 1;
        assert!(ops < 100);
    }
    assert!(r.done());
    // Block 0: 1 segment write + 8 reads; block 1: same segment, 8 reads.
    assert_eq!(segments, 1);
    assert_eq!(reads, 16);
    assert_eq!(ops, 17);
}

#[test]
fn eddc_defer_then_nack() {
    // DEFER retries the same op, then ACK continues.
    let mut r = EddcReader::new(1);
    let op = r.next_op().unwrap();
    r.submit(op, AuxResult::Defer).unwrap();
    r.submit(op, AuxResult::Defer).unwrap();
    assert!(!r.failed);
    // NACK fails the read permanently.
    let op2 = r.next_op().unwrap();
    assert_eq!(r.submit(op2, AuxResult::Nack), Err(EddcError::Nacked));
    assert!(r.next_op().is_none());
    // Retry exhaustion: 6 defers on one op.
    let mut r2 = EddcReader::new(1);
    let op = r2.next_op().unwrap();
    let mut k = 0;
    while k < 5 {
        assert!(r2.submit(op, AuxResult::Defer).is_ok());
        k += 1;
    }
    assert_eq!(
        r2.submit(op, AuxResult::Defer),
        Err(EddcError::DeferExhausted)
    );
    // Timeout fails too.
    let mut r3 = EddcReader::new(1);
    let op3 = r3.next_op().unwrap();
    assert_eq!(r3.submit(op3, AuxResult::Timeout), Err(EddcError::TimedOut));
}

#[test]
fn eddc_segments_and_determinism() {
    // 4 blocks cross two segments (0,0,1,1): segment rewrites at blocks 2.
    let mut r = EddcReader::new(4);
    let mut seq = [0u8; 64];
    let mut n = 0usize;
    while let Some(op) = r.next_op() {
        let code = match op {
            AuxOp::WriteSegment { segment } => 0x80 | segment,
            AuxOp::ReadChunk { offset, .. } => offset,
        };
        seq[n] = code;
        n += 1;
        r.submit(op, AuxResult::Ack).unwrap();
    }
    // 2 segment writes + 32 reads.
    assert_eq!(n, 34);
    assert_eq!(seq[0], 0x80);
    // Deterministic: same results replay the same op codes.
    let mut r2 = EddcReader::new(4);
    let mut m = 0usize;
    while let Some(op) = r2.next_op() {
        let code = match op {
            AuxOp::WriteSegment { segment } => 0x80 | segment,
            AuxOp::ReadChunk { offset, .. } => offset,
        };
        assert_eq!(code, seq[m]);
        m += 1;
        r2.submit(op, AuxResult::Ack).unwrap();
    }
    assert_eq!(m, n);
    // Zero-block read is immediately done with no ops.
    assert!(EddcReader::new(0).next_op().is_none());
}

fn sink_info(pq: bool, sm1: bool, bt2020: bool) -> SinkHdrInfo {
    SinkHdrInfo {
        hdr_static: Some(HdrStaticInfo {
            eotf_pq: pq,
            static_metadata_type1: sm1,
            ..HdrStaticInfo::NONE
        }),
        colorimetry: if bt2020 {
            Some(ColorimetryInfo {
                bt2020_rgb: true,
                ..ColorimetryInfo::NONE
            })
        } else {
            None
        },
    }
}

fn sink_from_decode(result: Result<SinkHdrInfo, HdrStaticError>) -> SinkHdrSupport {
    match result {
        Ok(info) => SinkHdrSupport::from_sink_hdr_info(&info),
        Err(_) => SinkHdrSupport::denied(),
    }
}

#[test]
fn sink_hdr_support_constructor_preserves_hdr10_static_gate() {
    assert_eq!(
        SinkHdrSupport::from_sink_hdr_info(&SinkHdrInfo::NONE),
        SinkHdrSupport::denied()
    );
    // PQ without Static Metadata Type 1 is not HDR10-static.
    let pq_only = sink_info(true, false, false);
    assert!(!pq_only.supports_hdr10_static());
    assert_eq!(
        SinkHdrSupport::from_sink_hdr_info(&pq_only),
        SinkHdrSupport::denied()
    );
    let pq_sm1 = sink_info(true, true, false);
    assert!(SinkHdrSupport::from_sink_hdr_info(&pq_sm1).hdr10_static);
    let pq_sm1_bt2020 = sink_info(true, true, true);
    assert!(pq_sm1_bt2020.supports_hdr10_static());
    assert!(pq_sm1_bt2020.supports_hdr10_output());
    assert!(SinkHdrSupport::from_sink_hdr_info(&pq_sm1_bt2020).hdr10_static);
    // SM1 alone cannot claim PQ.
    assert_eq!(
        SinkHdrSupport::from_sink_hdr_info(&sink_info(false, true, true)),
        SinkHdrSupport::denied()
    );
}

#[test]
fn sink_hdr_support_every_decode_error_denies() {
    let errors = [
        HdrStaticError::ShortBuffer { offset: 0 },
        HdrStaticError::Edid(EdidError::BadChecksum { block: 0 }),
        HdrStaticError::BadCta { offset: 0 },
        HdrStaticError::BadChecksum,
        HdrStaticError::BadRevision { revision: 2 },
        HdrStaticError::BadDataBlock { offset: 4 },
        HdrStaticError::BadExtendedTag { offset: 0 },
        HdrStaticError::BadLength { offset: 0, len: 2 },
        HdrStaticError::ReservedBitsSet { offset: 1 },
        HdrStaticError::InconsistentLuminance,
        HdrStaticError::DuplicateBlock { offset: 4 },
    ];
    for err in errors {
        assert_eq!(
            sink_from_decode(Err(err)),
            SinkHdrSupport::denied(),
            "{err:?}"
        );
    }
    // A real malformed EDID decode also fails closed to denied().
    assert_eq!(
        sink_from_decode(decode_edid_hdr_info(&[])),
        SinkHdrSupport::denied()
    );
}

fn drm_for_eotf(eotf: u8) -> DrmParams {
    DrmParams {
        eotf,
        metadata_type: 0,
        primaries: [34000, 16000, 13250, 34500, 7500, 3000],
        white_point: [15635, 16450],
        max_luminance: 1000,
        min_luminance: 1,
    }
}

#[test]
fn drm_rejected_when_sink_declares_no_hdr() {
    let no_hdr = SinkHdrSupport {
        hdr10_static: false,
    };
    let hdr = SinkHdrSupport { hdr10_static: true };
    // HDR-shaped frames (any nonzero EOTF) are rejected outright.
    for eotf in [1u8, 2, 255] {
        assert_eq!(
            encode_drm_for_sink(&drm_for_eotf(eotf), no_hdr),
            Err(InfoFrameError::UnsupportedBySink)
        );
    }
    // SDR-shaped (eotf 0) passes the gate and encodes unchanged.
    assert_eq!(
        encode_drm_for_sink(&drm_for_eotf(0), no_hdr).unwrap(),
        encode_drm(&drm_for_eotf(0)).unwrap()
    );
    // Declared support: byte-identical to the ungated encoder.
    assert_eq!(
        encode_drm_for_sink(&drm_for_eotf(1), hdr).unwrap(),
        encode_drm(&drm_for_eotf(1)).unwrap()
    );
    // Sink gate precedes payload validation: unsupported sink plus a
    // bad payload still reports the sink, never a framed packet.
    let mut bad = drm_for_eotf(1);
    bad.primaries[0] = 60_000;
    assert_eq!(
        encode_drm_for_sink(&bad, no_hdr),
        Err(InfoFrameError::UnsupportedBySink)
    );
    assert_eq!(
        encode_drm_for_sink(&bad, hdr),
        Err(InfoFrameError::BadPayload)
    );
}

fn hdr10_info_from_cvs(max: Option<u8>, frame: Option<u8>, min: Option<u8>) -> HdrStaticInfo {
    HdrStaticInfo {
        eotf_pq: true,
        static_metadata_type1: true,
        desired_content_max_luminance: max,
        desired_content_max_frame_average_luminance: frame,
        desired_content_min_luminance: min,
        ..HdrStaticInfo::NONE
    }
}

fn decode_hdr10_block(max: Option<u8>, frame: Option<u8>, min: Option<u8>) -> HdrStaticInfo {
    let mut body = [0x06u8, 0x04, 0x01, 0, 0, 0];
    let len = if max.is_some() { 6 } else { 3 };
    if let Some(m) = max {
        body[3] = m;
    }
    if let Some(f) = frame {
        body[4] = f;
    }
    if let Some(n) = min {
        body[5] = n;
    }
    decode_hdr_static_metadata_block(&body[..len]).unwrap()
}

#[test]
fn cv_to_cd_m2_exact_powers_and_fixed_integer_math() {
    assert_eq!(cv_to_cd_m2(0), 50);
    assert_eq!(cv_to_cd_m2(32), 100);
    assert_eq!(cv_to_cd_m2(64), 200);
    assert_eq!(cv_to_cd_m2(96), 400);
    assert_eq!(cv_to_cd_m2(128), 800);
    assert_eq!(cv_to_cd_m2(160), 1600);
    assert_eq!(cv_to_cd_m2(192), 3200);
    assert_eq!(cv_to_cd_m2(224), 6400);
    // Max code is monotonic and fits u16 cd/m^2; min CV=255 then
    // saturates the u16 0.0001-cd/m^2 field and must reject.
    let max_code = cv_to_cd_m2(255);
    assert!(max_code > 12_000 && max_code < 13_000, "{max_code}");
    assert_eq!(isqrt_u64(0), 0);
    assert_eq!(isqrt_u64(1), 1);
    assert_eq!(isqrt_u64(15), 3);
    assert_eq!(isqrt_u64(16), 4);
    assert_eq!(isqrt_u64(65025), 255);
}

#[test]
fn drm_golden_path_decode_sink_gate_encode_bytes() {
    const PRIMARIES: [u16; 6] = [34000, 16000, 13250, 34500, 7500, 3000];
    const WHITE: [u16; 2] = [15635, 16450];
    struct DrmGolden {
        max: Option<u8>,
        frame: Option<u8>,
        min: Option<u8>,
        exp_max: u16,
        exp_min: u16,
        exp_bytes: [u8; 30],
    }
    let goldens = [
        DrmGolden {
            max: None,
            frame: None,
            min: None,
            exp_max: 0,
            exp_min: 0,
            exp_bytes: [
                135, 1, 26, 14, 1, 0, 208, 132, 128, 62, 194, 51, 196, 134, 76, 29, 184, 11, 19,
                61, 66, 64, 0, 0, 0, 0, 0, 0, 0, 0,
            ],
        },
        DrmGolden {
            max: Some(64),
            frame: Some(32),
            min: Some(255),
            exp_max: 200,
            exp_min: 20000,
            exp_bytes: [
                135, 1, 26, 216, 1, 0, 208, 132, 128, 62, 194, 51, 196, 134, 76, 29, 184, 11, 19,
                61, 66, 64, 200, 0, 32, 78, 0, 0, 0, 0,
            ],
        },
        DrmGolden {
            max: Some(128),
            frame: Some(64),
            min: Some(51),
            exp_max: 800,
            exp_min: 3200,
            exp_bytes: [
                135, 1, 26, 95, 1, 0, 208, 132, 128, 62, 194, 51, 196, 134, 76, 29, 184, 11, 19,
                61, 66, 64, 32, 3, 128, 12, 0, 0, 0, 0,
            ],
        },
        DrmGolden {
            max: Some(192),
            frame: Some(128),
            min: Some(102),
            exp_max: 3200,
            exp_min: 51200,
            exp_bytes: [
                135, 1, 26, 186, 1, 0, 208, 132, 128, 62, 194, 51, 196, 134, 76, 29, 184, 11, 19,
                61, 66, 64, 128, 12, 0, 200, 0, 0, 0, 0,
            ],
        },
    ];
    for g in goldens {
        let info = decode_hdr10_block(g.max, g.frame, g.min);
        let sink = SinkHdrInfo {
            hdr_static: Some(info),
            colorimetry: Some(ColorimetryInfo {
                bt2020_rgb: true,
                ..ColorimetryInfo::NONE
            }),
        };
        // Model-typed HDR10 blob (layout OQ-5, never parsed by the gate).
        let blob = [0x01u8];
        let color_sink = ColorSinkHdrSupport::from_sink_hdr_info(&sink);
        assert_eq!(
            validate_hdr_metadata_blob_for_sink(&blob, color_sink),
            Ok(())
        );
        let drm = drm_params_from_hdr10(&info, PRIMARIES, WHITE).unwrap();
        assert_eq!(drm.max_luminance, g.exp_max);
        assert_eq!(drm.min_luminance, g.exp_min);
        assert_eq!(drm.eotf, 1);
        assert_eq!(drm.metadata_type, 0);
        let hdmi_sink = SinkHdrSupport::from_sink_hdr_info(&sink);
        let packet = encode_drm_for_sink(&drm, hdmi_sink).unwrap();
        assert_eq!(packet.len, 30);
        assert_eq!(&packet.bytes[..30], &g.exp_bytes);
        assert!(verify_infoframe(&packet));
    }
}

#[test]
fn drm_rejects_sdr_hlg_and_inconsistent_or_bad_primaries() {
    const PRIMARIES: [u16; 6] = [34000, 16000, 13250, 34500, 7500, 3000];
    const WHITE: [u16; 2] = [15635, 16450];
    // SDR sink: gate rejects the blob before any encode, and the
    // conversion refuses non-HDR10-static info.
    assert_eq!(
        validate_hdr_metadata_blob_for_sink(
            &[0x01],
            ColorSinkHdrSupport::from_sink_hdr_info(&SinkHdrInfo::NONE)
        ),
        Err(super::super::color_cursor_model::HdrMetadataError::UnsupportedBySink)
    );
    assert_eq!(
        encode_drm_for_sink(
            &drm_params_from_hdr10(
                &hdr10_info_from_cvs(Some(128), None, None),
                PRIMARIES,
                WHITE
            )
            .unwrap(),
            SinkHdrSupport::from_sink_hdr_info(&SinkHdrInfo::NONE)
        ),
        Err(InfoFrameError::UnsupportedBySink)
    );
    let non_hdr10 = [
        HdrStaticInfo::NONE,
        HdrStaticInfo {
            eotf_pq: true,
            ..HdrStaticInfo::NONE
        },
        HdrStaticInfo {
            static_metadata_type1: true,
            ..HdrStaticInfo::NONE
        },
        HdrStaticInfo {
            eotf_hlg: true,
            static_metadata_type1: true,
            ..HdrStaticInfo::NONE
        },
        HdrStaticInfo {
            eotf_hlg: true,
            ..hdr10_info_from_cvs(Some(128), None, None)
        },
    ];
    for info in non_hdr10 {
        assert_eq!(
            drm_params_from_hdr10(&info, PRIMARIES, WHITE),
            Err(HdrWireError::NotHdr10Static)
        );
    }
    let bad_prim = [50_001, 0, 0, 0, 0, 0];
    let ok = hdr10_info_from_cvs(Some(128), None, None);
    assert_eq!(
        drm_params_from_hdr10(&ok, bad_prim, WHITE),
        Err(HdrWireError::BadPrimaries)
    );
    assert_eq!(
        drm_params_from_hdr10(&ok, PRIMARIES, [0, 50_001]),
        Err(HdrWireError::BadPrimaries)
    );
    let bad_max = hdr10_info_from_cvs(None, None, Some(51));
    assert_eq!(
        drm_params_from_hdr10(&bad_max, PRIMARIES, WHITE),
        Err(HdrWireError::LuminanceInconsistent)
    );
    let bad_frame = hdr10_info_from_cvs(Some(64), Some(65), None);
    assert_eq!(
        drm_params_from_hdr10(&bad_frame, PRIMARIES, WHITE),
        Err(HdrWireError::LuminanceInconsistent)
    );
    // CV max-code saturation: max 12500-ish and min CV 255 overflows
    // the u16 0.0001-cd/m^2 field (max_cd * 100 > 65535).
    let max_sat = hdr10_info_from_cvs(Some(255), Some(255), Some(255));
    assert_eq!(
        drm_params_from_hdr10(&max_sat, PRIMARIES, WHITE),
        Err(HdrWireError::LuminanceInconsistent)
    );
}

#[test]
fn drm_sink_gate_exhaustive_over_eotf_and_support() {
    // Every EOTF byte value × both sink facts, valid payload:
    // rejected iff HDR-shaped and unsupported.
    let mut eotf = 0u32;
    while eotf <= 255 {
        for supported in [false, true] {
            let sink = SinkHdrSupport {
                hdr10_static: supported,
            };
            let got = encode_drm_for_sink(&drm_for_eotf(eotf as u8), sink);
            if eotf != 0 && !supported {
                assert_eq!(got, Err(InfoFrameError::UnsupportedBySink));
            } else {
                assert_eq!(got.unwrap(), encode_drm(&drm_for_eotf(eotf as u8)).unwrap());
            }
        }
        eotf += 1;
    }
}
