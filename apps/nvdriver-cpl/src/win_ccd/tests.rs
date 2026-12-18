use super::*;
use crate::display::PixelFormat;

#[test]
fn decodes_documented_pixel_format_values() {
    assert_eq!(decode_pixel_format(4), PixelFormat::Other(4));
    assert_eq!(decode_pixel_format(1), PixelFormat::Other(1));
    assert_eq!(decode_pixel_format(2), PixelFormat::Other(2));
    assert_eq!(decode_pixel_format(88), PixelFormat::Other(88));
}

#[test]
fn builds_topology_from_os_neutral_snapshots() {
    let topology = topology_from_snapshots(
        &[CcdPathSnapshot {
            source_id: 1,
            target_id: 2,
            source_mode_index: 1,
            target_mode_index: 0,
            active: true,
        }],
        &[
            None,
            Some(CcdSourceMode {
                width: 2560,
                height: 1440,
                pixel_format: 4,
            }),
        ],
        &[
            Some(CcdTargetMode {
                refresh_num: 144,
                refresh_den: 1,
            }),
            None,
        ],
        &["Test Panel".to_owned()],
        &[Some(AdvancedColorState {
            supported: true,
            enabled: true,
            wide_color_enforced: false,
            bits_per_channel: 10,
        })],
    );
    assert_eq!(topology.sources[0].name, "Test Panel");
    assert_eq!(topology.sources[0].mode.width, 2560);
    assert_eq!(topology.sources[0].mode.format, PixelFormat::Other(4));
    assert_eq!(topology.sources[0].advanced_color_enabled, Some(true));
}
