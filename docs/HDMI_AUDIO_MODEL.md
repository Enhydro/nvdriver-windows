# HDMI / DP-audio InfoFrame, ELD, and AUX E-DDC model

**[A]** Static analysis only. No VM execution, no hardware execution. This
doc describes `src/nvidia/src/gpu/display/hdmi_audio_model.rs` (plus
`hdmi_audio_model/tests.rs`): CEA-861 InfoFrame encoders, the HDA ELD
encoder, and the I2C-over-DP-AUX segmented E-DDC read sequencer. The KMD
owns every register write, ELD handoff, and AUX transaction; this module
builds bytes and decides next operations.

## InfoFrames

**[A]** Generic packer: HB(type, version, length) + DB0 checksum
(`256 - sum(HB + payload) mod 256`) + payload capped at 27 bytes, with
length guards and a verifier. AVI (VIC, RGB/YCbCr, aspect, quantization,
colorimetry, pixel repeat), Audio (channel count, coding type, sample
freq/size codes, channel allocation), HDMI VSIF (OUI `00-0C-03`, format,
optional HDMI VIC), and HDR DRM (EOTF, metadata type, RGB primaries and
white point in 0..50000, max/min luminance) follow the public CEA-861
packet shapes and field names. Every malformed input (overlong payload,
zero VIC, bad channel count, out-of-range primary) is rejected; every
corrupted byte fails verification. **[A]**

## ELD

**[A]** The 96-byte ELD structure (4-byte header with ELD version +
`baseline_eld_len`, 76-byte baseline with up to 15 3-byte SADs, speaker
allocation, monitor name, connector type, CEA version; 16-byte vendor
block) and the RM handoff
`NV0073_CTRL_CMD_DFP_SET_ELD_AUDIO_CAPS (0x731144)` come from the open
header `ctrl0073dfp.h:295-377`. SADs are parsed from CTA audio data blocks
(tag 1) with the public 3-byte layout (format code, channels-1, frequency
bitmap, detail byte); the speaker bitmap comes from the CTA speaker
allocation block (tag 4, 3 bytes LE). Monitor name and CEA revision come
through `edid.rs` (`monitor_name`, CTA revision); `edid.rs` exposes no
audio descriptors, so the tagged-block re-read here is bounds-checked and
duplicates no base parsing. Exact HDA bit packing of the header/flags is
UNVERIFIED and labeled as such; the RM control is symbolic only and never
issued from this module. **[A]**

## AUX E-DDC sequencer

**[A]** Segment pointer `0x30`, DDC offset `0x50`, 16-byte AUX bursts
(public VESA DP + E-DDC structure): the segment byte selects a 256-byte
window (two EDID blocks), then each block reads as eight 16-byte chunks.
`AUX_DEFER` retries the same op up to 5 times (policy bound, UNVERIFIED),
`I2C_NACK`/timeout fails the read. The sequencer is pure: the KMD feeds
`AuxResult`s and executes the emitted `AuxOp`s. **[A]**

## Tests

**[A]** Hand-built `[A]` vectors: AVI VIC-16 bytes + checksum, corrupted
checksum rejection, 2ch LPCM-48 Audio frame, VSIF with/without VIC, HDR DRM
+ out-of-range primary rejection, ELD SAD/speaker/name round-trip with
truncation and over-count rejection, two-block E-DDC golden op sequence
(segment + 16 reads), DEFER-then-ACK, NACK/timeout failure, retry
exhaustion, four-block two-segment walk, and determinism replays. **[A]**

## Not verified

- Exact HDA ELD bit packing and the RM ELD control's live use are
  UNVERIFIED (symbolic id only, per the header comment's own ECR pointer).
- CTA extension tags beyond audio/speaker/video, DisplayID audio, DSC
  audio, and multi-stream are out of scope.
- AUX electricals, link training, and the GSP-RM transport live with the
  KMD and `dp_link_model.rs`.
- Audible output on a receiver remains KMD + VM work. **[A]**
