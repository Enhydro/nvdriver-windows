#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayAudioSummary {
    pub source: &'static str,
    pub cea_revision: Option<u8>,
    pub vic: Option<u8>,
    pub sad_count: usize,
    pub avi_infoframe: Option<Vec<u8>>,
    pub audio_infoframe: Option<Vec<u8>>,
    pub eld: nv_win_core::gpu::display::hdmi_audio_model::EldSummary,
}

pub fn format_audio_summary(summary: &DisplayAudioSummary) -> String {
    format!(
        "Audio diagnostics source: {}\nCEA revision: {}  VIC: {}  SAD count: {}\nAVI InfoFrame bytes: {}\nAudio InfoFrame bytes: {}\nELD: version {} length {} SADs {} speaker bitmap {:#08x}\n",
        summary.source,
        summary.cea_revision.map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
        summary.vic.map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
        summary.sad_count,
        summary.avi_infoframe.as_ref().map_or_else(|| "unavailable".to_owned(), |bytes| format!("{} bytes", bytes.len())),
        summary.audio_infoframe.as_ref().map_or_else(|| "unavailable".to_owned(), |bytes| format!("{} bytes", bytes.len())),
        summary.eld.version,
        summary.eld.len,
        summary.eld.sad_count,
        summary.eld.speaker_bitmap24,
    )
}

/// Summarizes a supplied readback EDID, or a clearly labeled deterministic mock fixture.
pub fn display_audio_summary(edid: Option<&[u8]>) -> Result<DisplayAudioSummary, String> {
    use nv_win_core::gpu::display::{edid as edid_model, hdmi_audio_model as audio};
    let fixture_sad = audio::ShortAudioDesc {
        format_code: 1,
        max_channels: 2,
        freq_bitmap: 0x07,
        detail: 0x07,
    };
    let mut sads = [fixture_sad; audio::ELD_MAX_SADS];
    let (source, cea_revision, vic, sad_count) = match edid {
        None => ("mock_fixture", Some(3), Some(16), 1usize),
        Some(bytes) => {
            let base = edid_model::parse_base_block(bytes)
                .map_err(|error| format!("invalid EDID base block: {error:?}"))?;
            if bytes.len() < edid_model::EDID_BLOCK_LEN * (1 + usize::from(base.extension_count)) {
                return Err("EDID buffer is shorter than its declared extensions".to_owned());
            }
            let mut revision = None;
            let mut vic = None;
            let mut sad_count = 0usize;
            let mut block_index = 0usize;
            while block_index < usize::from(base.extension_count) {
                let start = (block_index + 1)
                    .checked_mul(edid_model::EDID_BLOCK_LEN)
                    .ok_or_else(|| "EDID extension offset overflow".to_owned())?;
                let end = start
                    .checked_add(edid_model::EDID_BLOCK_LEN)
                    .ok_or_else(|| "EDID extension end overflow".to_owned())?;
                let block = bytes
                    .get(start..end)
                    .ok_or_else(|| "truncated EDID extension".to_owned())?;
                if block.first().copied() == Some(edid_model::CTA_TAG) {
                    let parsed = edid_model::parse_cta_block(block)
                        .map_err(|error| format!("invalid CTA extension: {error:?}"))?;
                    revision = Some(parsed.revision);
                    vic = parsed.vics.first().copied().filter(|value| *value != 0);
                    let data_end = usize::from(block.get(2).copied().unwrap_or(0));
                    let mut offset = 4usize;
                    while offset < data_end {
                        let header = block
                            .get(offset)
                            .copied()
                            .ok_or_else(|| "truncated CTA data block".to_owned())?;
                        let tag = header >> 5;
                        let len = usize::from(header & 0x1f);
                        let payload_start = offset
                            .checked_add(1)
                            .ok_or_else(|| "CTA offset overflow".to_owned())?;
                        let payload_end = payload_start
                            .checked_add(len)
                            .ok_or_else(|| "CTA payload overflow".to_owned())?;
                        let payload = block
                            .get(payload_start..payload_end)
                            .ok_or_else(|| "CTA payload exceeds block".to_owned())?;
                        if tag == 1 {
                            let output = sads
                                .get_mut(sad_count..)
                                .ok_or_else(|| "SAD cursor exceeds model capacity".to_owned())?;
                            let used = audio::parse_sads(payload, output);
                            sad_count = sad_count
                                .checked_add(used)
                                .ok_or_else(|| "SAD count overflow".to_owned())?;
                            if sad_count > audio::ELD_MAX_SADS {
                                return Err(
                                    "CTA audio descriptors exceed model capacity".to_owned()
                                );
                            }
                        }
                        offset = payload_end;
                    }
                }
                block_index += 1;
            }
            ("supplied_edid", revision, vic, sad_count)
        }
    };
    let selected_sads = sads
        .get(..sad_count)
        .ok_or_else(|| "SAD list is outside model capacity".to_owned())?;
    let mut eld_buffer = audio::EldBuffer {
        bytes: [0; audio::ELD_BUFFER_SIZE],
        len: 0,
    };
    audio::encode_eld(
        &audio::EldInputs {
            cea_edid_ver: cea_revision.unwrap_or(0),
            connector: audio::EldConnector::Hdmi,
            support_hdcp: false,
            support_ai: false,
            speaker_bitmap24: 0,
            sad_count,
        },
        selected_sads,
        &[],
        &mut eld_buffer,
    )
    .map_err(|error| format!("ELD model rejected input: {error:?}"))?;
    let eld = audio::decode_eld_summary(
        eld_buffer
            .bytes
            .get(..eld_buffer.len)
            .ok_or_else(|| "ELD length exceeds buffer".to_owned())?,
    )
    .map_err(|error| format!("ELD summary rejected output: {error:?}"))?;
    let avi_infoframe = vic
        .and_then(|vic| {
            audio::encode_avi(&audio::AviParams {
                vic,
                ycbcr420: false,
                colorspace: audio::AviColorspace::Rgb,
                aspect_16_9: true,
                full_range: false,
                colorimetry_709: true,
                pixel_repeat: 0,
            })
            .ok()
        })
        .map(|packet| packet.bytes.iter().take(packet.len).copied().collect());
    let audio_infoframe = selected_sads.first().and_then(|sad| {
        let coding = match sad.format_code {
            1 => audio::AudioCoding::Pcm,
            2 => audio::AudioCoding::Ac3,
            3 => audio::AudioCoding::Mpeg1,
            4 => audio::AudioCoding::Mp3,
            5 => audio::AudioCoding::Mpeg2,
            6 => audio::AudioCoding::Aac,
            7 => audio::AudioCoding::Dts,
            _ => return None,
        };
        let sample_freq_code = [
            (0x04, 3),
            (0x02, 2),
            (0x01, 1),
            (0x10, 5),
            (0x08, 4),
            (0x20, 6),
            (0x40, 7),
        ]
        .iter()
        .find_map(|(mask, code)| (sad.freq_bitmap & mask != 0).then_some(*code))?;
        let sample_size_code = if sad.is_lpcm() {
            if sad.detail & 0x04 != 0 {
                3
            } else if sad.detail & 0x02 != 0 {
                2
            } else if sad.detail & 0x01 != 0 {
                1
            } else {
                0
            }
        } else {
            0
        };
        audio::encode_audio(&audio::AudioParams {
            channels: sad.max_channels,
            coding,
            sample_freq_code,
            sample_size_code,
            channel_allocation: 0,
        })
        .ok()
        .map(|packet| packet.bytes.iter().take(packet.len).copied().collect())
    });
    Ok(DisplayAudioSummary {
        source,
        cea_revision,
        vic,
        sad_count,
        avi_infoframe,
        audio_infoframe,
        eld,
    })
}
