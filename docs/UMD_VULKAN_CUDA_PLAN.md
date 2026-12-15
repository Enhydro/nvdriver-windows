# UMD plan: Vulkan ICD, OpenGL, and the CUDA question

Hand-written plan. Not generated. **[A]** Static analysis of this repository
plus public specifications only. No code in this document was run, nothing
was submitted to a GPU, and there is no VM (`[VM]`) or hardware (`[H]`)
evidence for any layer named here. This document creates no crate, changes
no INF, and registers nothing in any registry.

## Purpose and scope

[`CLAUDE.md`](../CLAUDE.md:44) names the non-D3D user-mode layers as planned
work: "Windows User-Mode Clients (DWM · Direct3D 11/12 · Vulkan · OpenGL ·
CUDA / AI)" over an "Open User-Mode Driver Layer (WDDM Graphics UMD · Vulkan
ICD · CUDA Runtime)". This plan turns that one line into ranked,
smallest-first steps for three different problems, which must not be
conflated:

1. **Vulkan on Windows** — a real, implementable target: a Khronos loader
   ICD written in pure Rust, talking to the existing pure-Rust WDDM KMD
   through public `D3DKMT*` thunks plus the repo's private submit envelopes.
2. **OpenGL on Windows** — a target with two routes (native ICD, or a
   Zink-style mapping layer over the new Vulkan ICD) that should not be
   chosen until the Vulkan device and shader path exists.
3. **CUDA** — mostly *not* a target. The CUDA runtime, driver library, and
   compiler toolchain are proprietary NVIDIA software. The clean-room scope
   in §6 is a public-spec compute path only, under a different name, with
   no CUDA compatibility claim of any kind.

Everything below sits on the shared KMD substrate the repo already models
offline (§2). No user-mode layer may be advertised to an application —
loader-visible, registry-visible, or INF-visible — before the substrate it
depends on passes its own offline gate. That ordering rule is the point of
this document.

## Evidence rules (binding on all three layers)

- **[A]** This document. **[V]** host unit tests next to the code changed.
  **[VM]** a disposable VFIO Windows VM run with a captured log. **[H]**
  bare-metal silicon. A loader, WGL, or runtime "working" in a host test is
  **[V]** at most.
- **Never claim conformance.** For Vulkan, Khronos requires the Adopter
  Program and a passed Conformance Test Suite (CTS) submission before the
  words "conformant", "compliant", or the Vulkan name/logo may be used for
  an implementation ([Vulkan CTS guide](https://docs.vulkan.org/guide/latest/vulkan_cts.html),
  [Khronos trademark guidelines](https://www.khronos.org/legal/khronos-trademark-guidelines)).
  This plan uses the phrase **"conformant-looking"** in exactly one narrow
  sense: the loader discovers the ICD, negotiates the loader interface, and
  the two-call enumeration protocol behaves per the public loader-interface
  document. It does not mean conformant, compliant, certified, or
  CTS-passing, and no artifact may say otherwise.
- **Never claim CUDA compatibility.** No `cuda*` ABI compatibility, no
  PTX/SASS execution compatibility, no "runs CUDA applications". See §6.
- **Fail with the spec's own error, never with fake success.** Every entry
  point that has a `VkResult` (or equivalent) return must return the honest
  code for "not implemented here": `VK_ERROR_EXTENSION_NOT_PRESENT`,
  `VK_ERROR_OUT_OF_DEVICE_MEMORY`, `VK_ERROR_INITIALIZATION_FAILED`, or an
  empty enumeration with `VK_SUCCESS`, as appropriate per entry point —
  and only a code the entry point's own refpage lists as a documented
  failure for that function. `VK_ERROR_INCOMPATIBLE_DRIVER` is documented
  for `vkCreateInstance` apiVersion mismatch; it is **not** a documented
  return of pipeline or swapchain creation (§§3.4–3.5) and must never be
  prescribed there. Entry points that return
  `void` (all `vkCmd*` recording calls) cannot fail honestly — so the
  functions that would make them reachable (pipeline/device creation) must
  fail first. Advertising a device whose draws silently do nothing is
  prohibited by this plan. (The Evidence-rules bullet above and §3.4 pin
  which error codes each creation function may actually return.)
- **No synthetic hardware events.** No fake fences completing, no fake
  vsync, no fake present success. This matches the repo's existing
  no-synthetic-events audit posture and the flip-chain model's rule that
  the only completion authority is a proven hardware vblank
  ([FLIP_CHAIN_MODEL.md](FLIP_CHAIN_MODEL.md)).
- **Provenance quarantine for pre-existing Vulkan/CUDA-named codecs.**
  [`wddm.rs`](../src/common/abi/src/wddm.rs:225) already contains
  OpenGL/Vulkan-named escape query codecs and `KmdCuda*` codecs
  (`KmdCudaApiVersion`, `KmdCudaSyncObj`, `KmdCudaP2pCaps`,
  `KmdCudaUvaRange`), and comments there cite a proprietary user-mode DLL
  by name and address. Under the repo clean-room rule those citations are
  not a usable source. Step 0 (§7) audits and re-derives or retires them
  against public sources before any layer builds on them. Their existence
  is recorded in §1 as mapping only.

## 1. What exists in the repo today (mapping)

| Layer / piece | Repo location | State |
| --- | --- | --- |
| WDDM KMD (`nvdriver_wddm.sys`) | [`kernel-wddm/`](../kernel-wddm/Cargo.toml) (excluded from root workspace, built by `tools/build_sys.ps1`) | Pure-Rust miniport; submit wiring for private envelopes is validator-only (see below) |
| Wire/WDDM ABI crate (`nv-win-abi`) | [`src/common/abi/`](../src/common/abi/Cargo.toml), root workspace member ([`Cargo.toml`](../Cargo.toml:3)) | `umd_submit.rs` NVDU/NVSA/NVSB/NVSC codecs + host tests |
| GPU core crate (`nv-win-core`) | [`src/nvidia/`](../src/nvidia/Cargo.toml), root workspace member | Pure models listed in §2; `umd_submit_valid.rs` fail-closed KMD-side validator |
| D3D11 UMD crate | [`umd/nvdriver-umd/`](../umd/nvdriver-umd/Cargo.toml) — its own `[workspace]`, `cdylib`+`rlib` named `nvdriver_umd64`, **not** a root-workspace member | D3D11 `OpenAdapter10_2` scaffold only ([`lib.rs`](../umd/nvdriver-umd/src/lib.rs:38)); most operations return `E_NOTIMPL`, "not yet a usable renderer" ([`lib.rs`](../umd/nvdriver-umd/src/lib.rs:6)); optional `warp-delegate` feature returns WARP's own tables |
| Vulkan ICD | — | **Does not exist.** No crate, no manifest, no `vk_icd*` export anywhere in the tree |
| OpenGL ICD / WGL layer | — | **Does not exist.** Only the INF registry value below |
| CUDA runtime/driver | — | **Does not exist, and will not exist under that name** (§6). Only the quarantined `KmdCuda*` codecs noted above |
| Driver packaging | [`packaging/inf/nvdriver_wddm.inf`](../packaging/inf/nvdriver_wddm.inf:156) | `UserModeDriverName` and `OpenGLDriverName` currently name DLLs this repo does not build (`nvwgf2umx.dll`, `nvoglv64.dll` at lines 156–158). Those values must not be treated as registration of our drivers; see OPEN-1 |
| Control panel app | [`apps/nvdriver-cpl/`](../apps/nvdriver-cpl/Cargo.toml) | Unrelated to any loader-facing layer; out of scope here |

Two consequences follow. First, there is no Vulkan/OpenGL/CUDA code to
extend — the plan is greenfield on top of the D3D11 UMD's *patterns*
(host-tested pure models `[V]`, thin FFI seams, honest `E_NOTIMPL` returns), not
on top of its D3D tables. Second, the existing D3D11 UMD cannot be reused
as a Vulkan transport without a deliberate decision, because its
`warp-delegate` mode consciously bypasses our driver entirely.

## 2. Shared prerequisites: what must exist first

All three layers converge on the same KMD substrate. The repo models each
piece offline already; the plan's job is ordering, not invention. **[A]**

1. **Device/context creation in the KMD**, reachable from user mode.
   Today the private-envelope validator is wired into the KMD
   (`DxgkDdiCreateContext` private data and `DxgkDdiEscape`), but valid
   envelopes "change no execution path" yet
   ([UMD_KMD_SUBMIT_ABI.md](UMD_KMD_SUBMIT_ABI.md:54)). A Vulkan ICD needs
   real device/context/allocation lifetimes owned by `dxgkrnl`, via the
   public thunks in §3.3.
2. **Resource creation**: allocations with format/tiling/size, GPU VA
   reservation and mapping. Models: [VIDMM_MODEL.md](VIDMM_MODEL.md)
   (GA10x GMMU v2 page tables), [VRAM_VASPACE_MODEL.md](VRAM_VASPACE_MODEL.md)
   (VRAM/BAR1/GART segment planner + VA allocator),
   [SCANOUT_BACKING_MODEL.md](SCANOUT_BACKING_MODEL.md).
3. **Command submission**: channel allocation, GPFIFO pushbuffers,
   doorbells, completion. Models: [CHANNEL_ALLOC_MODEL.md](CHANNEL_ALLOC_MODEL.md),
   [ENGINE_PUSH_MODEL.md](ENGINE_PUSH_MODEL.md), [SUBMIT_MODEL.md](SUBMIT_MODEL.md).
   The D3D-shaped NVCS record stream ([UMD_CMDSTREAM.md](UMD_CMDSTREAM.md))
   is the UMD-side recording format today; §3.4 decides how Vulkan command
   buffers relate to it.
4. **Synchronization**: monotonically ordered fences/semaphores with
   completion sourced from hardware progress, never synthesized. Models:
   `submit_model` fence discipline, [HW_QUEUE_MODEL.md](HW_QUEUE_MODEL.md)
   (monitored-fence timelines), [PRESENT_MODEL.md](PRESENT_MODEL.md).
5. **Shader execution**: translating a public shader IR (SPIR-V for
   Vulkan) into work the engines can run. Today `engine_push_model` emits
   NOP/PCAS/sync method streams, and the simulation oracle explicitly does
   not execute compute/3D shader programs beyond counters
   ([SIM_GPU_MODEL.md](SIM_GPU_MODEL.md), "UNVERIFIED Items"). The existing
   DXBC decoder/interpreter in the D3D11 UMD crate
   ([UMD_DXBC.md](UMD_DXBC.md)) is D3D-specific; it is a style reference for
   bounded host-tested decoders, not a SPIR-V implementation.
6. **Display/present**: scanout backing, flip programming, and
   hardware-vblank-sourced completion. Models: [FLIP_CHAIN_MODEL.md](FLIP_CHAIN_MODEL.md)
   (hardware-vblank-only token completion), [PRESENT_MODEL.md](PRESENT_MODEL.md),
   [FIRST_MODESET_MODEL.md](FIRST_MODESET_MODEL.md),
   [MODESET_MATRIX_MODEL.md](MODESET_MATRIX_MODEL.md).
7. **An offline oracle to prove the seams end-to-end without a GPU**:
   [SIM_GPU_MODEL.md](SIM_GPU_MODEL.md)'s `SimGpuPlatform` composes the
   VidMm/GMMU/channel/push/submit models over simulated VRAM. Every step in
   §7 before step 8 is proven against it, never against hardware.

The private submit contract these layers share already exists and is
host-tested but **NOT-GPU-VERIFIED** ([UMD_KMD_SUBMIT_ABI.md](UMD_KMD_SUBMIT_ABI.md:7)):
`NVDU` device envelopes (engine types include compute = 7), `NVSA`
allocation envelopes (DXGI-shaped formats), `NVSB` submit descriptors
(monotonic fence, patch list), `NVSC` caps blobs, all version 1 with
FNV-1a checksums and a fail-closed validator. Vulkan/OpenGL/compute layers
extend this contract; they do not get a second, parallel one.

## 3. Vulkan on Windows

### 3.1 Loader discovery and registration (public Khronos contract)

The Khronos Vulkan loader discovers ICDs on Windows from the registry and
from JSON manifests ([Loader and Driver Interface](https://github.com/KhronosGroup/Vulkan-Loader/blob/main/docs/LoaderDriverInterface.md),
"Driver Discovery on Windows"):

- `HKLM\SOFTWARE\Khronos\Vulkan\Drivers` — each **value name is a manifest
  path**, each value data is `REG_DWORD 0`. A non-zero data disables that
  driver. 32-bit processes on 64-bit Windows read
  `HKLM\SOFTWARE\WOW6432Node\Khronos\Vulkan\Drivers` instead.
- The loader also scans display-adapter and software-component registry
  keys written by the display driver installer — the same adapter-class
  area the INF and the OpenGL registration (§5) live in:
  `...Control\Class\{Adapter GUID}\000X\VulkanDriverName` and
  `...Control\Class\{SoftwareComponent GUID}\000X\VulkanDriverName`, plus
  `VulkanDriverNameWow` siblings (32-bit drivers on 64-bit Windows) under
  both GUIDs. These values are `REG_SZ` or `REG_MULTI_SZ` (a list of
  manifest paths) naming **full absolute paths** to JSON manifests. The
  adapter-key `VulkanDriverName` is the PnP-tied location this repo's
  packaging should use (step 2 templates must name it explicitly).
- Environment variables exist for development: the override pair
  (`VK_ICD_FILENAMES` / `VK_DRIVER_FILES`) and the additive
  `VK_ADD_DRIVER_FILES`. All are ignored for elevated processes; they are
  a test harness feature, never the install path.

The manifest is JSON with `file_format_version` and an `ICD` object naming
`library_path` (the DLL) and `api_version` (the Vulkan API version the ICD
was written against), per the same loader-interface document. Registration
therefore has three artifacts, in this order: the ICD DLL, its JSON
manifest, and the registry value pointing at the manifest. None of them
exists in this repo today; §7 steps 1–2 create them as *templates with
tests*, and installation remains a separate, later, user-gated packaging
change.

### 3.2 Loader↔ICD interface: negotiation and dispatch

Per the same public loader-interface document, the ICD's exports — and,
from interface version 7, the functions queryable through
`vk_icdGetInstanceProcAddr` with a `NULL` instance — are the whole
contract with the loader:

- `vk_icdGetInstanceProcAddr` — must be exported; the loader calls it to
  obtain every other entry point, instance-level first. Returning `NULL`
  for an unsupported name is the correct answer, not an error code.
- `vk_icdNegotiateLoaderICDInterfaceVersion` — negotiates loader/ICD
  interface versions. Older loaders assume versions 0/1 when the export is
  missing; from interface version 7 it is obtained *through*
  `vk_icdGetInstanceProcAddr` rather than as a direct export. The ICD must
  behave correctly under both shapes, and the plan's host tests (§7 step 1)
  pin the negotiation matrix.
- `vk_icdGetPhysicalDeviceProcAddr` (interface v4) — answers name queries
  for entry points whose first parameter is a `VkPhysicalDevice`: the
  driver must return the pointer only for such a supported entry point,
  and `NULL` for anything else (device-first entry points, unknown
  names). Optional in v4 generally, but **mandatory for a driver that
  supports physical-device extension entry points**, and from v7 it must
  be queryable through `vk_icdGetInstanceProcAddr`. Omitting it breaks
  loader handling of physical-device extension entry points the loader
  does not know — the crash class v4 was added to fix.
- `vk_icdEnumerateAdapterPhysicalDevices` (interface v6, **Windows
  only**) — enumerates the physical devices bound to one adapter LUID
  (two-call count protocol), returning the *same* `VkPhysicalDevice`
  handles `vkEnumeratePhysicalDevices` returns, so the loader can sort
  adapters by system preference. From v7 it too must be queryable
  through `vk_icdGetInstanceProcAddr` with a `NULL` instance. Exporting
  either function directly remains allowed for older loaders.
- At v7 the three functions above (`Negotiate…`, `GetPhysicalDevice…`,
  `EnumerateAdapter…`) are the complete queryable-with-`NULL`-instance
  surface; step 1 tests all three shapes (direct export, v7 query, and
  absent-`NULL` for anything else).
- **Dispatchable-handle rule:** every dispatchable handle the ICD creates
  (`VkInstance`, `VkPhysicalDevice`, `VkDevice`, `VkQueue`, …) points to a
  struct whose first member is the loader-data magic (`VK_LOADER_DATA`);
  the loader overwrites that first word with its dispatch-table pointer.
  Our handle structs must therefore reserve the first word and never store
  our own data there. This is the single most likely early bug, so step 1
  tests it directly.

### 3.3 How the ICD talks to the KMD: three options, one recommendation

**[A] Inference, not a documented Vulkan contract:** this plan proposes
that a Windows Vulkan ICD acts as an ordinary user-mode client of
`dxgkrnl.sys` through the public `D3DKMT*` thunk family exported by
`gdi32.dll`. No cited Khronos or Microsoft page documents a Vulkan ICD
calling these thunks; the inference rests on the documented OpenGL ICD
channel below plus the public `D3DKMT*` headers themselves (in `gdi32.dll`,
e.g. `D3DKMTSubmitCommand` documented for GPU-VA contexts). Treat the
recommendation as sound engineering inference to be proven at step 5/6,
never as a citation.
The thunk family ([D3DKMT header index](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmthk/))
includes: open adapter (`D3DKMTOpenAdapterFromDeviceName` / `…FromHdc`), create
device/context, create/destroy allocations
([`D3DKMTCreateAllocation`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmthk/nf-d3dkmthk-d3dkmtcreateallocation)),
synchronization objects, submit
([`D3DKMTSubmitCommand`](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmthk/nf-d3dkmthk-d3dkmtsubmitcommand)
for GPU-VA contexts, or the hardware-queue submit forms), query adapter
info, and escape. `dxgkrnl` routes each call to the matching
`DxgkDdi*` entry point in `nvdriver_wddm.sys`; the Direct3D runtime is not
involved. For the **OpenGL** ICD this channel *is* documented:
Microsoft's kernel-mode-support page instructs the OpenGL ICD to load
`Gdi32.dll` and resolve the `D3DKMT*` kernel-access functions directly,
and the `D3DKMTCreateAllocation` page notes "The OpenGL ICD uses the
D3DKMTCreateAllocation function to create allocations and resources".
Extending the same channel to a Vulkan ICD is this plan's inference
(see the box above), not a documented Vulkan pattern.

| Option | Mechanism | Verdict |
| --- | --- | --- |
| **A. Public `D3DKMT*` thunks (primary)** | ICD calls `D3DKMT*` in `gdi32.dll`; private driver-data fields of create/submit structs carry our `NVDU`/`NVSA`/`NVSB` envelopes | **Adopt.** Lifetimes (adapter/device/context/allocation/fence) are owned and reference-counted by `dxgkrnl` exactly as for D3D UMDs; no D3D semantics leak in; documented for OpenGL ICDs, **inferred** for Vulkan (see above) |
| **B. Via a D3D11 device underneath** | ICD internally creates a D3D11 device (our UMD) and submits through it | Reject as the shipping path. Vulkan allocation/queue/sync semantics map lossily onto D3D11 concepts, costs an extra translation and copy layer, and risks silently falling back to WARP through the existing `warp-delegate` scaffold. Acceptable only as an offline simulator backend behind the same seam trait (§7 step 5) |
| **C. Private escape only** | Everything through `D3DKMTEscape` → `DxgkDdiEscape` with NVCS/NVSB payloads | Reject alone; adopt as A+C. Escape cannot substitute for `dxgkrnl`-owned context/allocation/fence lifetimes, and today the KMD escape path answers `NOT_SUPPORTED` for non-envelope payloads and changes no execution path for valid ones. Use escape only for caps/version queries and bespoke submit fields the public structs have no room for |

**Recommendation: A + C.** Standard thunks own the object lifetimes;
private data carries the versioned envelopes from
[UMD_KMD_SUBMIT_ABI.md](UMD_KMD_SUBMIT_ABI.md); escape is a side channel
for queries, never the submit path of record.

Relation to the existing contract, concretely: `NVDU.node_ordinal` selects
the WDDM node (graphics/compute/copy queue families map to nodes, capped
by the validator at 0..=7); `NVSA` allocation private data carries our
format/tiling/size decisions, which means a **Vulkan-format → `NVSA`
format mapping table** is new pure-model work (host-tested, fail-closed on
unknown formats); `NVSB.fence_value` is the monotonic timeline both
Vulkan semaphores/fences and WDDM monitored fences translate into;
`NVSC` caps quoting already refuses impossible requests before they reach
the KMD. The validator's rules (magic/version/checksum, ownership,
checked arithmetic) apply unchanged — a Vulkan ICD must never be able to
talk the KMD into accepting a submission the D3D UMD could not.

One open translation problem is recorded, not solved, in §3.4/OPEN-4:
NVCS is a D3D-shaped record stream. Vulkan command buffers are recorded
differently (resource-state-machine + SPIR-V pipelines), so the ICD needs
its own record format whose *submit envelope* is `NVSB` but whose payload
may be engine pushbuffers (§2 item 3) rather than NVCS records.

### 3.4 Command recording and shaders (the hard core)

- `vkCmd*` functions return `void`. Therefore no graphics/compute pipeline
  or draw/dispatch entry point may become reachable until recording,
  submission, and execution are real. The honest gate for unsupported
  SPIR-V is therefore **device creation and feature advertisement**
  (`VK_ERROR_FEATURE_NOT_PRESENT` is a documented `vkCreateDevice`
  failure): a device that cannot execute a shader subset never advertises
  it, so pipeline creation with unsupported SPIR-V is unreachable by
  construction. For the residual case where a pipeline call is reached
  anyway, only codes documented for that entry point may be returned —
  for `vkCreateGraphicsPipelines`/`vkCreateComputePipelines` those are
  `VK_ERROR_OUT_OF_HOST_MEMORY`, `VK_ERROR_OUT_OF_DEVICE_MEMORY`,
  `VK_ERROR_UNKNOWN`, `VK_ERROR_VALIDATION_FAILED`, plus
  `VK_ERROR_INVALID_SHADER_NV` (listed for both)
  ([refpage](https://docs.vulkan.org/refpages/latest/refpages/source/vkCreateGraphicsPipelines.html)).
  `VK_ERROR_INCOMPATIBLE_DRIVER` is **not** among them — it is the
  `vkCreateInstance` apiVersion-mismatch code — and returning it from
  pipeline creation would itself be a spec violation. Never accept a
  pipeline we cannot execute.
- SPIR-V is the public Khronos shader IR for Vulkan. Parsing/validation
  may study the open-source [SPIRV-Tools](https://github.com/KhronosGroup/SPIRV-Tools)
  and [SPIRV-Headers](https://github.com/KhronosGroup/SPIRV-Headers);
  translating SPIR-V to engine work is our own pure-Rust model work,
  extending the `engine_push_model` pattern (bounded, checked, host-tested
  encoders `[V]`; unsupported constructs fail closed). The first real targets in
  §7 are deliberately tiny: buffer copy (no shader), then one trivial
  compute kernel, then one static triangle — never a general compiler.
- Memory model: `VkDeviceMemory` ↔ `NVSA` allocation + VA reservation
  (§2 item 2). Sparsity, residency, and external-memory features stay
  unadvertised (`VK_ERROR_FEATURE_NOT_PRESENT`) until the models say
  otherwise.

### 3.5 WSI: surface, swapchain, present

Windows windowing integration is public and small at the surface:
`VK_KHR_surface` plus `VK_KHR_win32_surface`, whose
`vkCreateWin32SurfaceKHR` takes an `HINSTANCE` and an `HWND`
([VK_KHR_win32_surface refpage](https://docs.vulkan.org/refpages/latest/refpages/source/VK_KHR_win32_surface.html)).
Surface capabilities (formats, present modes, extents) must be derived
from the display models (§2 item 6), not invented.

Present is the constraint, not the surface. `vkQueuePresentKHR` maps to
the KMD present/flip path and must obey the flip-chain rule: completion
only from a proven hardware vblank, in-order exactly-once retirement
([FLIP_CHAIN_MODEL.md](FLIP_CHAIN_MODEL.md)). Until the KMD flip path is
wired and VM-proven, the honest shape is the same gate as §3.4:
`VK_KHR_swapchain` is never enabled at device creation and surface-support
queries answer not-supported, so `vkCreateSwapchainKHR` is unreachable.
Its documented failures do **not** include
`VK_ERROR_INCOMPATIBLE_DRIVER` (they are `VK_ERROR_INITIALIZATION_FAILED`,
`VK_ERROR_SURFACE_LOST_KHR`, `VK_ERROR_NATIVE_WINDOW_IN_USE_KHR`,
out-of-memory, `VK_ERROR_UNKNOWN`, `VK_ERROR_VALIDATION_FAILED`, …)
([refpage](https://docs.vulkan.org/refpages/latest/refpages/source/vkCreateSwapchainKHR.html))
— never prescribe that code here, and never fake a swapchain that
presents into nothing. The alternative transport — Vulkan images shared
to DXGI via a public external-memory-win32 extension and presented by
DWM through D3D — is recorded as OPEN-5; it is not the first path because
it adds a second present authority to reason about.

### 3.6 Minimal entry-point ladder (what "conformant-looking" means here)

Smallest-first; each rung is shippable while the next returns honest
errors. This ladder is the *definition* used by the conformance wording
rule in the Evidence section.

| Rung | Entry points | Honest behavior until real |
| --- | --- | --- |
| V0 negotiation | `vk_icdGetInstanceProcAddr`, `vk_icdNegotiateLoaderICDInterfaceVersion`, `vk_icdGetPhysicalDeviceProcAddr`, `vk_icdEnumerateAdapterPhysicalDevices` | Correct negotiation for loader interface versions 0–7 (missing-export and via-`GetInstanceProcAddr`-with-`NULL`-instance shapes for all three v7 functions); `vk_icdGetPhysicalDeviceProcAddr` returns pointers only for supported physical-device-first entry points; `NULL` for everything else |
| V1 instance | `vkCreateInstance`, `vkDestroyInstance`, `vkEnumerateInstanceVersion`, `vkEnumerateInstanceExtensionProperties`, `vkEnumerateInstanceLayerProperties`, `vkEnumeratePhysicalDevices` | Empty extension/layer lists with `VK_SUCCESS`; physical-device enumeration returns **count 0 with `VK_SUCCESS`** (two-call protocol honored). An app sees "no Vulkan GPU", which is the truth |
| V2 device skeleton | `vkCreateDevice`, `vkDestroyDevice`, `vkGetDeviceProcAddr`, `vkGetDeviceQueue`, `vkGetDeviceMemoryProperties`, `vkGetPhysicalDeviceProperties/Features/FormatProperties/QueueFamilyProperties` | Only advertised once one physical device is real. Features all-zero except what is implemented; limits derived from §2 models. Queue submit of a *copy-only* command buffer is the first real execution (§7 step 6) |
| V3 sync + memory | fences/events/semaphores, `vkWaitForFences`, `vkAllocateMemory`, buffers/images | Map to §2 items 2+4; unimplemented feature bits fail creation, never silently no-op |
| V4 pipelines | shader modules, graphics/compute pipelines, command pools/buffers `vkCmd*` | `void` functions; unreachable until V2–V3 execute for real on the oracle |
| V5 WSI | `vkCreateWin32SurfaceKHR`, swapchain, `vkQueuePresentKHR` | Unreachable until flip completion is hardware-sourced (§3.5) |

Note the deliberate asymmetry: rungs V0–V1 are useful (loader discovery,
tooling, `vulkaninfo`-style enumeration showing zero devices) and cannot
lie, because they create nothing executable. Rung V2 is the first rung
that can lie, so it is gated on the copy-queue oracle proof.

## 4. Prerequisites already satisfied vs. explicitly not

From the repo's own model documents, **[A]**: resource/VA planning
(`vidmm_model`, `gmmu_ga10x`, `vram_vaspace_model`), channel/push/submit
(`channel_alloc_model`, `engine_push_model`, `submit_model`), queue/fence
scheduling (`hw_queue_model`), present/flip *decision* models
(`present_model`, `flip_chain_model`), and a composed offline oracle
(`sim_gpu_model`) all exist as host-tested pure models. Explicitly **not**
satisfied: any of them wired end-to-end through `kernel-wddm` to hardware
execution; SPIR-V parsing/translation; shader program execution of any
kind on the oracle; hardware-sourced flip completion in the KMD. §7
orders the work so each new layer consumes a model only after the model
is proven against the oracle or the KMD gate that owns it.

## 5. OpenGL on Windows

### 5.1 How Windows loads an OpenGL ICD (public Microsoft contract)

`opengl32.dll` is Microsoft's OpenGL runtime. Per
[Loading an OpenGL Installable Client Driver](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/loading-an-opengl-installable-client-driver):
the runtime calls `D3DKMTQueryAdapterInfo` with
`KMTQAITYPE_UMOPENGLINFO`; `dxgkrnl` answers from the adapter-class key
`HKLM\System\CurrentControlSet\Control\Class\{Adapter GUID}\0000\`, which
holds `OpenGLDriverName` (REG_SZ, our future ICD DLL name),
`OpenGLVersion` (REG_DWORD, validated by the runtime), and `OpenGLFlags`
(bit 1 suppresses the finish-before-swap call), plus `…Wow` siblings for
32-bit ICDs on 64-bit Windows. The runtime then loads the named DLL and
uses its ICD export set, with WGL functions resolved through the ICD
rather than linked directly. Kernel-side expectations on our KMD are in
[Kernel-Mode Support to the OpenGL Installable Client Driver](https://learn.microsoft.com/en-us/windows-hardware/drivers/display/providing-kernel-mode-support-to-the-opengl-installable-client-driver)
and the `_D3DKMT_OPENGLINFO` structure page; the exact ICD export list and
calling conventions must be pinned from those public WDK pages at
implementation time (OPEN-6) — this plan deliberately does not guess them
here. One established fact is enough for planning: Microsoft documents
that the OpenGL ICD itself uses `D3DKMTCreateAllocation` (§3.3), so an
OpenGL layer and a Vulkan ICD converge on the same thunk substrate and
the same `NVSA`/`NVSB` envelopes.

Current INF state matters here: `OpenGLDriverName` =
`"nvoglv64.dll"` ([`nvdriver_wddm.inf`](../packaging/inf/nvdriver_wddm.inf:157))
names a DLL this repo does not build. Until a real ICD exists, that value
must be treated as a placeholder to remove or replace in a packaging
change (OPEN-1), never as a working registration — pointing the OpenGL
runtime at a missing or foreign DLL breaks every OpenGL application on
the machine, which is worse than advertising no ICD at all.

### 5.2 Route 1 — native OpenGL ICD (own WGL/GL implementation)

Implement the ICD exports and WGL entry points in Rust on top of the
§3.3 thunks: pixel-format selection, contexts and share lists,
framebuffer objects, GLSL compilation to engine work.

- **Pros:** direct control; no dependency on the Vulkan layer's maturity;
  matches the documented Windows shape exactly.
- **Cons:** largest surface of the three routes. Full GL state machinery,
  threading/currentness rules, legacy profiles, and a GLSL→GPU compiler
  problem that duplicates §3.4's SPIR-V problem unless shaders are routed
  through SPIR-V anyway. Every bug is visible to every OpenGL app the
  moment the INF value is set.
- **Gate:** do not set `OpenGLDriverName` to our DLL until context
  creation + one drawing path execute for real on the oracle (§7 step 9);
  before that, the honest state is *no registration*.

### 5.3 Route 2 — mapping layer over Vulkan (Zink-style)

Write our own Rust OpenGL-over-Vulkan translator: GL objects and state map
to Vulkan objects (§3.6 rungs V2–V4) instead of to engines directly.
Zink proves the shape: Mesa's Zink is "a Gallium driver that emits
Vulkan API calls instead of targeting a specific GPU architecture"
([Zink documentation](https://docs.mesa3d.org/drivers/zink.html)). Zink
is open-source (Mesa, MIT) and may be *studied*; the repo's pure-Rust rule
means we would reimplement a bounded core-profile subset in Rust, not
vendor the C.

- **Pros:** one substrate to bring up (§2) serves both APIs; GLSL ES can
  target SPIR-V once (§3.4) instead of growing a second compiler; host
  tests can exercise the translation against the same oracle.
- **Cons:** hard-blocked behind Vulkan device + pipeline + sync rungs;
  GL semantics (immediate state changes, error behavior, context
  currency) mismatch Vulkan's recorded model and need a translation
  layer of their own; still a large surface (WGL contexts, pixel formats,
  swap) even for a subset.
- **Gate:** starts only after §7 step 7 (copy queue on oracle) and is
  scoped to a declared subset (e.g. core-profile, named extensions only)
  with everything else returning honest GL errors.

### 5.4 Route 3 — over the existing D3D11 UMD (rejected for now)

Translate OpenGL to D3D11 calls executed by our D3D11 UMD (the ANGLE
shape). Rejected at this time: the D3D11 UMD is itself a scaffold whose
operations mostly return `E_NOTIMPL` (§1), so this route multiplies two
unfinished translation layers and inherits the WARP-delegation problem.
Revisit only if the D3D11 UMD becomes a real renderer first (OPEN-7).

**Recommendation:** no OpenGL work beyond the INF placeholder cleanup
(OPEN-1) until the Vulkan ladder reaches V2. Then choose Route 2 for a
bounded subset, because it reuses the SPIR-V and sync work instead of
duplicating it; keep Route 1 as the fallback if Vulkan translation costs
prove prohibitive at the step-7 gate.

## 6. CUDA: honest scope

### 6.1 What CUDA is, legally and technically

The CUDA Toolkit — runtime API (`cudart`), driver API library, `nvcc`,
`ptxas`, NVRTC, and math libraries — is proprietary NVIDIA software
distributed under the [CUDA Toolkit EULA](https://docs.nvidia.com/cuda/archive/12.8.1/eula/index.html),
and the programming model is documented in NVIDIA's
[CUDA Programming Guide](https://docs.nvidia.com/cuda/cuda-programming-guide/).
A clean-room driver project may not copy proprietary headers, may not
reimplement a binary-compatible `libcuda`/`cudart` from observation of
the closed implementation, and may not bundle NVIDIA's compiler
toolchain. This plan honors all three prohibitions without exception.

### 6.2 Exactly out of scope

- Any binary-compatible CUDA runtime or driver library (`cudart`,
  `libcuda` behavior cloned so that CUDA-compiled binaries run).
- `nvcc` / `ptxas` / NVRTC equivalents that consume CUDA source or PTX
  and emit NVIDIA SASS; PTX/SASS binary compatibility in any form.
- CUDA graphs, cooperative groups, dynamic parallelism, MPS, NCCL,
  cuBLAS/cuFFT/cuDNN and every other CUDA-library surface.
- The names: no artifact, crate, DLL, INF entry, or document produced by
  this work may be called "CUDA", imply CUDA support, or use NVIDIA CUDA
  trademarks. The pre-existing `KmdCuda*` codec names in
  [`wddm.rs`](../src/common/abi/src/wddm.rs:1384) are legacy names under
  the §1 quarantine — step 0 decides rename-vs-retire; they are not a
  compatibility promise.

### 6.3 Exactly in scope (public-spec compute only)

- **A compute path via public specifications**: the Vulkan compute subset
  of §3.4 (SPIR-V compute shaders through core Vulkan 1.x compute), executed on the compute engine through the same
  channel/submit/fence models (§2). This is a *Vulkan* compute path, not
  a CUDA path.
- **Our own small compute protocol, if ever needed**, defined from
  scratch in this repo (own IR = bounded SPIR-V subset, own envelope =
  `NVSB` with `NVDU` engine type 7/compute), with its own name. It would
  be specified by a future document deriving only from public specs and
  open-source kernel models (`channel_alloc_model`'s compute class,
  `engine_push_model`'s PCAS builders) — and it is gated behind the same
  shader-execution gate as Vulkan compute (§7 step 8). No such protocol
  is designed here.
- **Kernel-side open-source pieces** already modeled from
  `open-gpu-kernel-modules` (channel allocation, submission, memory):
  in scope as they already are for the KMD, and they do not imply any
  user-mode CUDA surface.
- **Public-spec alternatives** (OpenCL, SYCL/Level Zero) are *not*
  adopted by this plan; choosing one is OPEN-8. They are mentioned only
  to mark the boundary: a future compute layer must pick exactly one
  public target and name it honestly.

### 6.4 What the pre-existing `KmdCuda*` codecs are

Escape-query codecs (`api_version`, sync object, P2P caps, UVA range) in
the ABI crate with host round-trip tests — wire shapes only. They are
not a runtime, not a driver library, not evidence of CUDA support, and
under quarantine (§1) they may not be built upon until their provenance
is re-established from public sources or they are retired.

## 7. Ranked steps (smallest first, with offline proofs)

Each step names its deliverable and its offline proof. "Offline proof"
means host tests (`cargo test`) against pure models or the
`SimGpuPlatform` oracle — never a VM run, which remains a separate,
user-gated stage per `docs/GPU_BRINGUP_GUIDE.md`. Proposed crate names are
proposals for the implementing change to confirm, not created here.

| Step | Deliverable | Offline proof / exit criterion |
| --- | --- | --- |
| 0. Provenance quarantine | Audit note for the Vulkan/OpenGL-named and `KmdCuda*` codecs in [`wddm.rs`](../src/common/abi/src/wddm.rs:225): per-codec verdict (re-derive from public sources, rename, or retire); same pass over the INF DLL-name placeholders (§5.1) | Audit doc landed; no codec gains a new caller in the same change |
| 1. Vulkan shim skeleton (rung V0) | New user-mode crate (proposed `umd/nv-vulkan-icd`, own workspace like `nvdriver-umd`): exports `vk_icdGetInstanceProcAddr` + negotiation + `vk_icdGetPhysicalDeviceProcAddr` + `vk_icdEnumerateAdapterPhysicalDevices`; pure-Rust name→function-pointer table; handle structs with reserved loader-data first word | Host tests: negotiation matrix for loader interface 0–7 (both export shapes; all three v7 functions queryable with `NULL` instance); physical-device proc-addr returns `NULL` for device-first and unknown names; adapter enumeration two-call protocol with stable handles; reserved-first-word layout asserted with `offset_of!` |
| 2. Manifest + registration templates | JSON manifest generator (pure function `manifest_json(api_version, library_path) -> String`) + documented registry values (§3.1, naming the adapter-key `VulkanDriverName`/`VulkanDriverNameWow` explicitly) as packaging templates under `packaging/`; no installer, no registry writes | Host tests: generated JSON parses, required fields present, disabled-driver (`REG_DWORD != 0`) semantics documented in test names; golden-file comparison |
| 3. Instance rung (V1) | `vkCreateInstance`/`vkDestroyInstance`, version + extension/layer enumeration, physical-device enumeration | Host tests: two-call enumeration protocol (count query then fill) for counts 0 and N; enabling any extension returns `VK_ERROR_EXTENSION_NOT_PRESENT`; **zero physical devices** |
| 4. Pure device-property model | Queue-family, memory-type, format-property, and limits *models* derived from §2 (node ordinals, segment sizes, validator caps), with a Vulkan-format→`NVSA`-format mapping table | Host tests vs. `submit_model`/`vram_vaspace_model` constants; unknown format fails closed; no device advertised yet |
| 5. `D3DKMT*` seam (option A+C) | Trait seam in the ICD crate: `open_adapter`, `create_device/context`, `create_allocation`, `create_sync`, `submit`, `escape_query`; Windows impl behind `#[cfg(windows)]` importing `gdi32.dll` thunks; recording fake for host tests. Envelope construction reuses `nv-win-abi` `umd_submit` builders | Host tests against the recording fake (golden envelope bytes via the existing `Wire` round-trips); `cargo test` on non-Windows never links `gdi32`; PE-import audit for the Windows build is a later **[V]** step |
| 6. Copy queue on the oracle (rungs V2–V3, minimal) | Buffer allocation (`NVSA`) + `vkCmdCopyBuffer` recording → pushbuffer translation → `submit_model` ring → `SimGpuPlatform` execution; fence completion from simulated hardware progress only | Oracle test: bytes land in simulated VRAM, fence advances only on simulated completion, stale/ahead fences rejected (mirroring `submit_model` rules). **This is the gate for advertising one physical device** |
| 7. Device rung (V2) | `vkCreateDevice` etc. (§3.6) with all-zero features except implemented copy capability; queue families from step 4 | Host tests driven through the fake seam; unsupported feature bits at creation return `VK_ERROR_FEATURE_NOT_PRESENT`; everything not in step 6 still fails honestly |
| 8. SPIR-V compute subset | Bounded SPIR-V parser/validator (reject-by-default) + translation of one trivial compute kernel to engine work; requires a shader-execution extension to the oracle first (explicitly *not* modeled today, §2 item 5) | Oracle test: kernel result bytes in simulated memory; unsupported opcodes never advertised (`VK_ERROR_FEATURE_NOT_PRESENT` at device creation) and, if reached anyway, pipeline creation returns only a documented failure code — never `VK_ERROR_INCOMPATIBLE_DRIVER` (§3.4); fuzz corpus over the parser with no panics |
| 9. Graphics subset + OpenGL decision gate | One static-triangle graphics pipeline (V4 minimal); **then** the §5 route decision recorded as a new doc | Oracle/test proof of the triangle path; OpenGL route (2 preferred) scoped to a named subset; INF `OpenGLDriverName` still unset until context+draw execute on the oracle |
| 10. WSI (V5) | `VK_KHR_win32_surface`, swapchain, `vkQueuePresentKHR` on the flip-chain discipline | Blocked on KMD hardware-vblank wiring + a **[VM]** run owned by the bring-up plan; until then swapchain creation fails honestly (§3.5). No synthetic present success, ever |

Ordering notes: steps 0–3 cannot lie and may land in any order relative
to KMD work. Steps 4–5 are pure-model/seam work that can proceed while
the KMD submit path (§2 item 1) is being wired. Step 6 is the first step
that touches execution semantics and is therefore the first step gated on
the oracle. Steps 8–10 each *extend* a proven subset; none of them may
widen advertised features ahead of its oracle proof.

## 8. OPEN questions

- **OPEN-1 (packaging, flagged by this plan):** the INF currently names
  DLLs the repo does not build for `UserModeDriverName` /
  `InstalledDisplayDrivers` / `OpenGLDriverName`
  ([`nvdriver_wddm.inf`](../packaging/inf/nvdriver_wddm.inf:156)). Owner
  decision needed: remove, point at the real `nvdriver_umd64.dll` once
  the D3D UMD is real, or keep as a documented VM-only delegation? Until
  decided, no new layer may add registry points at unbuilt DLLs.
- **OPEN-2:** Should the Vulkan ICD crate live under `umd/` as its own
  workspace (mirroring `nvdriver-umd`) or join the root workspace?
  Mirroring keeps `gdi32` FFI out of the `no_std` crates; root membership
  simplifies `cargo test --workspace` gating. Decide at step 1.
- **OPEN-3:** Which loader-interface version floor do we target (support
  0/1 legacy shape, or require ≥7)? A ≥7 target must make all three v7
  functions queryable through `vk_icdGetInstanceProcAddr` with a `NULL`
  instance (`vk_icdNegotiateLoaderICDInterfaceVersion`,
  `vk_icdGetPhysicalDeviceProcAddr`,
  `vk_icdEnumerateAdapterPhysicalDevices`); a lower floor decides which
  of the latter two are exported directly. Affects test matrix at step 1.
- **OPEN-4:** Vulkan command-buffer payload format: reuse NVCS records,
  emit engine pushbuffers directly, or define a Vulkan-shaped record
  stream under the same `NVSB` envelope (§3.3)? Decide at step 5 with a
  prototype copy-only translation feeding step 6.
- **OPEN-5:** Direct flip present vs. DXGI-shared-image present through
  DWM (§3.5) — decide at step 10 based on which present authority the
  KMD actually wires first.
- **OPEN-6:** Pin the exact OpenGL ICD export set and WGL resolution
  rules from public WDK pages before any Route-1/2 code (§5.1). This
  plan intentionally does not enumerate them from memory.
- **OPEN-7:** Does the D3D11 UMD reach "real renderer" status on its own
  roadmap? If yes, re-evaluate OpenGL Route 3 (§5.4); if no, it stays
  rejected.
- **OPEN-8:** Public-spec compute target beyond Vulkan compute (§6.3):
  none (Vulkan only), OpenCL, or SYCL/Level Zero? And the name of any
  repo-own compute protocol. No CUDA-adjacent naming under any outcome.
- **OPEN-9:** Shader execution model: what is the smallest honest
  SPIR-V-subset → engine translation that the oracle can execute
  (step 8 prerequisite)? This is likely the largest research item in
  the plan and may need its own REA-first document from open headers.
- **OPEN-10:** 32-bit story: do we ship WOW6432Node registry entries and
  a 32-bit ICD/OpenGL-Wow DLL at all, or declare 64-bit-only? The loader
  and OpenGL contracts both define the 32-bit shapes; silence is also an
  answer, but it must be a recorded one.
- **OPEN-11:** Signing/distribution: test-signing inside disposable VMs
  is the established path; nothing in this plan changes the requirement
  for properly signed builds on real machines. Loader manifest
  registration on a user's machine is an installer action, never a
  side effect of running tests.

## 9. Public sources used

All external claims above derive from these public documents (no
proprietary headers, binaries, or decompiled output were consulted):

- Khronos Vulkan-Loader, Loader and Driver Interface (discovery,
  manifest format, negotiation, dispatchable handles):
  <https://github.com/KhronosGroup/Vulkan-Loader/blob/main/docs/LoaderDriverInterface.md>
- Vulkan specification, WSI / `VK_KHR_win32_surface`:
  <https://docs.vulkan.org/refpages/latest/refpages/source/VK_KHR_win32_surface.html>
- Vulkan refpages, documented return codes for pipeline and swapchain
  creation (basis for the §3.4/§3.5 error-code corrections):
  <https://docs.vulkan.org/refpages/latest/refpages/source/vkCreateGraphicsPipelines.html>,
  <https://docs.vulkan.org/refpages/latest/refpages/source/vkCreateComputePipelines.html>,
  <https://docs.vulkan.org/refpages/latest/refpages/source/vkCreateSwapchainKHR.html>
- Vulkan CTS and conformance wording:
  <https://docs.vulkan.org/guide/latest/vulkan_cts.html> and
  <https://www.khronos.org/legal/khronos-trademark-guidelines>
- SPIR-V tooling/headers (open source, for study):
  <https://github.com/KhronosGroup/SPIRV-Tools>,
  <https://github.com/KhronosGroup/SPIRV-Headers>
- Microsoft Learn, Loading an OpenGL Installable Client Driver:
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/loading-an-opengl-installable-client-driver>
- Microsoft Learn, Kernel-Mode Support to the OpenGL ICD:
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/providing-kernel-mode-support-to-the-opengl-installable-client-driver>
- Microsoft Learn, `D3DKMT*` thunk header index and
  `D3DKMTCreateAllocation` / `D3DKMTSubmitCommand` pages (noting the
  OpenGL ICD's use of `D3DKMTCreateAllocation`):
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmthk/>
- Microsoft Learn, WDDM architecture (`gdi32.dll` as the user-mode
  thunk library):
  <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/windows-vista-and-later-display-driver-model-architecture>
- Mesa Zink documentation (OpenGL-over-Vulkan shape):
  <https://docs.mesa3d.org/drivers/zink.html>
- NVIDIA CUDA Toolkit EULA and Programming Guide (cited only to scope
  what is proprietary and therefore out of bounds):
  <https://docs.nvidia.com/cuda/archive/12.8.1/eula/index.html>,
  <https://docs.nvidia.com/cuda/cuda-programming-guide/>

Repo sources are cited inline by relative path. Claims about repo state
(crate membership, INF values, codec existence) were read from the tree
at the base commit of this change; if the tree moves, §1 and §5.1 must be
re-checked before reuse.
