# EDID parser (VESA 1.4 + CTA-861)

**[A]** Static analysis only. No VM execution, no hardware execution. This
doc describes the hand-written parser in
`src/nvidia/src/gpu/display/edid.rs` and the mode list in
`src/nvidia/src/gpu/display/mode_list.rs`. Field layouts below follow the
public VESA E-EDID 1.4 and CTA-861 structure descriptions by section (no
spec text copied): base header/vendor/version/basic/established/standard/
descriptors/extension-count/checksum, DTD field order, monitor descriptor
tags, CTA tag/revision/dtd-offset/data-blocks/DTDs/checksum, DisplayID tag.

## What it parses

**[A]** Base block (128 B): header magic, 3-letter manufacturer ID, product,
serial, week/year, version 1 / revision, digital-vs-analog input, bit depth,
interface, size in cm, gamma, features, established timings I/II/III bits,
8 standard timings, 4 x 18-byte descriptors (DTD: pixel clock, H/V active
and blank, sync offsets/widths/polarities, interlace (DTD byte 17 bit 7:
1 = interlaced, 0 = progressive, per VESA E-EDID), image size; monitor
name 0xFC; range limits 0xFD; serial 0xFF; others reserved), extension count,
modulo-256 checksum. Every short or bad-magic or bad-checksum input returns
`Err(EdidError::...)` with the byte offset. **[A]**

**[A]** CTA-861 extension (128 B, tag 0x02): revision, DTD offset, video data
block VIC list with native bit, HDMI VSDB (OUI `00-0C-03`), HDMI Forum VSDB
(OUI `C4-5D-D8`), colorimetry and HDR static extended tags, YCbCr420 video
and capability-map extended tags (length recorded, payload skipped), DTDs
after the data-block collection, checksum. Overlong data blocks that cross
the DTD offset are rejected. DisplayID extension (tag 0x70) is detected,
checksum-validated, and returned as `DisplayIdUnsupported` so the caller can
skip it safely; it is documented UNSUPPORTED and contributes no modes. **[A]**

**[A]** Mode list (`mode_list.rs`, bounded 64, deduplicated): DTDs with
computed refresh (`pclk / (htotal * vtotal)`, doubled for interlaced),
established modes (VGA map), standard timings, CTA VICs through the verified
table (VICs 1-5, 16-19, 31, 32, 34, 63, 64, 93-99, 102, 107), CTA DTDs.
First base DTD is preferred. `nearest_mode(w,h,hz)` scores size error times
1000 plus refresh error. `to_klog` emits a stable
`edid modes=<n> pref=<WxHxhz> name=<ascii>` line with the same no-alloc
formatter style as `head_readback.rs`. **[A]**

## VIC table

**[A]** Verified CTA-861 VIC rows used by the parser: 1 (640x480p60), 2/3
(720x480p60), 4 (1280x720p60), 5 (1920x1080i60), 16 (1920x1080p60), 17/18
(720x576p50), 19 (1280x720p50), 31 (1920x1080p50), 32 (1920x1080p24), 34
(1920x1080p30), 63/64 (1920x1080p120/p100), 93-97 (3840x2160p24/25/30/50/60),
98/99 (4096x2160p24/25), 102 (4096x2160p60), 107 (3840x2160p100). CTA VIC 107
timing (990 MHz class) is the least independently corroborated row in this
table and is flagged for the KMD lead to recheck against the connected
sink before advertising 4K100. **[A]**

## Test vectors

**[A]** All vectors are hand-built from the header layouts above and labeled
`[A]`: 1080p60 DTD monitor, 4K60 CTA-VIC monitor, corrupted-checksum block,
truncated inputs at every length 0..=256, DisplayID-only extension, and a
single-byte-corruption loop asserting no panic on any variant. **[A]**

## Not verified

- DisplayID 1.x/2.0 payload decode is intentionally absent (detect + skip).
- CTA audio/speaker/vendor payloads beyond presence bits are not decoded.
- Exact sink-native flag handling for multi-VIC sinks is limited to the VIC
  mask; the KMD still prefers the first base DTD per the contract above.
- VIC 107 pixel-clock exactness needs a second source before use. **[A]**
