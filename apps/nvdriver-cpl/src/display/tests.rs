use super::*;

fn edid_with_cta_audio() -> [u8; 256] {
    let mut edid = [0u8; 256];
    let header = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
    if let Some(slot) = edid.get_mut(..8) {
        slot.copy_from_slice(&header);
    }
    if let Some(slot) = edid.get_mut(18) {
        *slot = 1;
    }
    if let Some(slot) = edid.get_mut(19) {
        *slot = 4;
    }
    if let Some(slot) = edid.get_mut(126) {
        *slot = 1;
    }
    let base_sum = edid
        .get(..127)
        .map(|bytes| bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
    if let (Some(sum), Some(checksum)) = (base_sum, edid.get_mut(127)) {
        *checksum = 0u8.wrapping_sub(sum);
    }
    if let Some(block) = edid.get_mut(128..256) {
        if let Some(byte) = block.get_mut(0) {
            *byte = 0x02;
        }
        if let Some(byte) = block.get_mut(1) {
            *byte = 0x03;
        }
        if let Some(byte) = block.get_mut(2) {
            *byte = 10;
        }
        if let Some(byte) = block.get_mut(4) {
            *byte = 0x23;
        }
        if let Some(byte) = block.get_mut(5) {
            *byte = 0x09;
        }
        if let Some(byte) = block.get_mut(6) {
            *byte = 0x07;
        }
        if let Some(byte) = block.get_mut(7) {
            *byte = 0x07;
        }
        if let Some(byte) = block.get_mut(8) {
            *byte = 0x41;
        }
        if let Some(byte) = block.get_mut(9) {
            *byte = 16;
        }
        let sum = block
            .get(..127)
            .map(|bytes| bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)));
        if let (Some(sum), Some(checksum)) = (sum, block.get_mut(127)) {
            *checksum = 0u8.wrapping_sub(sum);
        }
    }
    edid
}

#[test]
fn validates_sample_mode_and_topology() {
    let topology = sample_topology();
    topology.validate().unwrap();
    assert_eq!(
        format_mode(topology.sources[0].mode),
        "1920x1080 @ 60.000 Hz Rgb8"
    );
}

#[test]
fn rejects_invalid_refresh_and_hdr_format() {
    let mut topology = sample_topology();
    topology.sources[0].mode.refresh_den = 0;
    assert!(topology.validate().is_err());
    topology.sources[0].mode.refresh_den = 1;
    topology.sources[0].hdr_enabled = true;
    assert!(topology.validate().is_err());
    topology.sources[0].mode.format = PixelFormat::ScRgb16Float;
    topology.validate().unwrap();
}

#[test]
fn rejects_duplicate_active_targets() {
    let mut topology = sample_topology();
    let mut second = topology.sources[0].clone();
    second.source_id = 1;
    topology.sources.push(second);
    assert!(topology.validate().is_err());
}

#[test]
fn permits_clone_paths_that_share_a_source() {
    let mut topology = sample_topology();
    let mut second = topology.sources[0].clone();
    second.target_id = 257;
    topology.sources.push(second);
    assert!(topology.validate().is_ok());
}

#[test]
fn validates_mode_plans_without_applying_them() {
    let plan = parse_mode_plan("3840x2160@120", Some("hdr10"), Some("vrr=on")).unwrap();
    assert!(plan.hdr10 && plan.vrr);
    assert!(parse_mode_plan("1920x1080@60", Some("sdr"), Some("vrr=off")).is_ok());
    assert!(parse_mode_plan("1920x1080@60", Some("hdr10"), Some("vrr=maybe")).is_err());
    assert!(parse_mode_plan("10x10@60", None, None).is_err());
}

#[test]
fn mpo_check_uses_shared_model_and_marks_its_caps_as_offline_policy() {
    let plan = parse_mode_plan("1920x1080@60", None, Some("vrr=on")).unwrap();
    let result = validate_mpo_plan(plan, 3);
    assert!(result.supported);
    assert_eq!(result.requested_planes, 3);
    assert_eq!(result.capability_source, "offline_model_profile");
    assert!(result.aggregate_bits_per_second.is_some());
    assert!(result.frame_time_us.is_some());
    assert!(!validate_mpo_plan(plan, 5).supported);

    let hdr = parse_mode_plan("3840x2160@120", Some("hdr10"), None).unwrap();
    assert!(validate_mpo_plan(hdr, 1).supported);
    let out_of_range_vrr = parse_mode_plan("1920x1080@165", None, Some("vrr=on")).unwrap();
    assert!(!validate_mpo_plan(out_of_range_vrr, 1).supported);
}

#[test]
fn audio_diagnostics_encode_fixture_and_parse_supplied_edid() {
    let fixture = display_audio_summary(None).unwrap();
    assert_eq!(fixture.source, "mock_fixture");
    assert_eq!(fixture.sad_count, 1);
    assert!(fixture.avi_infoframe.is_some());
    assert!(fixture.audio_infoframe.is_some());
    assert_eq!(fixture.eld.sad_count, 1);

    let edid = edid_with_cta_audio();
    let parsed = display_audio_summary(Some(&edid)).unwrap();
    assert_eq!(parsed.source, "supplied_edid");
    assert_eq!(parsed.vic, Some(16));
    assert_eq!(parsed.sad_count, 1);
    assert!(parsed.audio_infoframe.is_some());

    let mut invalid = edid;
    if let Some(byte) = invalid.get_mut(127) {
        *byte ^= 1;
    }
    assert!(display_audio_summary(Some(&invalid)).is_err());
}

#[test]
fn apply_guard_defaults_to_validation_and_rolls_back_uncommitted_changes() {
    let plan = parse_mode_plan("2560x1440@144", None, None).unwrap();
    let mut applier = MockCcdApplier::default();
    let original = applier.topology.clone();
    DisplayApplyGuard::validate_only(&mut applier, plan).unwrap();
    assert_eq!(applier.topology, original);
    assert_eq!(applier.applied_count, 0);
    {
        let guard = DisplayApplyGuard::begin(&mut applier, plan).unwrap();
        assert_eq!(guard.applier.topology.sources[0].mode.width, 2560);
    }
    assert_eq!(applier.topology, original);
}

#[test]
fn apply_guard_can_commit_and_restores_after_partial_failure() {
    let plan = parse_mode_plan("1280x720@60", None, None).unwrap();
    let mut applier = MockCcdApplier::default();
    DisplayApplyGuard::begin(&mut applier, plan)
        .unwrap()
        .commit();
    assert_eq!(applier.topology.sources[0].mode.width, 1280);
    let before_failure = applier.topology.clone();
    applier.fail_after_apply = true;
    assert!(DisplayApplyGuard::begin(
        &mut applier,
        parse_mode_plan("1600x900@60", None, None).unwrap()
    )
    .is_err());
    assert_eq!(applier.topology, before_failure);
}
