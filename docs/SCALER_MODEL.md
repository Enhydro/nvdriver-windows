# Display scaling viewport model (pure integer geometry)

**[A]** Static analysis from public WDDM/VidPn scaling concepts and repo `vidpn_model::Scaling`; **[V]** offline tests in [`src/nvidia/src/gpu/display/scaler_model.rs`](../src/nvidia/src/gpu/display/scaler_model.rs) and [`scaler_model/tests.rs`](../src/nvidia/src/gpu/display/scaler_model/tests.rs). No VM or hardware execution. The model emits viewport rectangles only; it contains no EVO register constants and no caller.

## Modes and exact math

**[A]** `plan_viewport(mode, source, target)` supports `Stretched` (full target rectangle), `Centered` (1:1 source-size rectangle centered; refuses a source larger than target), `AspectFit` (largest aspect-true floor-rounded rectangle fitting inside target, centered), and `Integer` (`factor = floor(min(target_w/source_w, target_h/source_h))`, source multiplied by factor and centered; factor below 1 refuses). All arithmetic is exact integer math with no floats, heap, or unsafe; zero-sized inputs, degenerate aspect-fit results, overflow, and oversize centered sources fail closed with typed errors.

## Tests

**[V]** Oracles cover stretched full-bleed, 4:3 centered in 1080p, 4:3/16:9 aspect-fit in both directions, integer 320x240 into 1920x1080 (`4x`, 1280x960 at `(320,60)`), factor-1 identity, factor-0 rejection, input validation, `Viewport::fits_within`, property sweeps (integer viewport subset of native, centered remainder symmetry, aspect ratio within one pixel, factor-1 identity), and a 500-case deterministic fuzz over sizes and modes.

## UNVERIFIED / open questions

- **OPEN:** `vidpn_model::Scaling` numeric WDK enum mappings remain UNVERIFIED; the KMD must map typed modes only after a WDK-host measurement.
- **OPEN:** Integer scaling image quality requires nearest-neighbour sampling end-to-end. Whether the EVO output scaler path can guarantee that is UNVERIFIED; if it blends, the honest output is aspect-fit with a stated filter, never an "integer" quality claim.
- **OPEN:** Rotation combined with integer scaling, portrait target orientation, and interlaced sources are out of scope (interlaced stays rejected by `modeset_matrix_model`); no bandwidth estimator is applied inside this geometry model.
- **[A]** Scaler tap programming, viewport register validation, and integration into any KMD path are gate-5 work and are not done here.
