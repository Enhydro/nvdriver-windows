# UMD DXBC decoder and shader VM

Hand-written. Not generated. Host tests `[V]` decode containers and step a software interpreter. Nothing here was submitted to a GPU. **NOT-GPU-VERIFIED.**

The numeric layout follows the public section names in the Windows SDK/WDK header `d3d11TokenizedProgramFormat.hpp`: Version Token, Opcode Format, Instruction Operand Format, Extended Instruction Operand Format, Custom-Data Block, Resource Declaration, and Temp Register Declaration. Opcode numbers were checked against that header's enumerator order and against the winapi binding of the same header (`ADD` is 0, `MOV` is 54, `SAMPLE` is 69, `DCL_TEMPS` is 104, `RCP` is 129). This note does not copy the header's tables. The index-field width is taken from the operand section's bit ranges; the header's mask macro names only two of the three bits, so representation value 4 is marked **UNVERIFIED** against that macro.

## Container

| Offset | Field |
|---|---|
| 0 | magic `DXBC` |
| 4 | 16-byte digest, not checked. Public notes describe it as MD5 of the container with these bytes cleared |
| 20 | `u32` container version word |
| 24 | `u32` total size in bytes |
| 28 | `u32` chunk count (this parser accepts at most 12) |
| 32 | `u32` chunk offsets |

Each chunk is a 4-byte tag, a `u32` payload size, then the payload. `SHDR` and `SHEX` hold the token stream. `ISGN`, `OSGN`, `OSG5`, `PCSG`, `RDEF`, `STAT`, and `SFI0` are bounds-checked and otherwise ignored. A truncated table, an offset that overflows, or a payload that runs past the container is an error. The parser does not allocate.

## Token stream

The first dword is the version token: minor in bits 0..3, major in bits 4..7, program type in bits 16..31 (`ps` 0, `vs` 1, `gs` 2, `hs` 3, `ds` 4, `cs` 5). Accepted models are 4.0, 4.1, and 5.0. The second dword is the dword length of the stream, including those two words.

An opcode token stores the opcode in bits 0..10, saturate at bit 13, the zero/nonzero test at bit 18, the dword length in bits 24..30, and an extended-token chain at bit 31. Operands carry a component count, a mask, swizzle, or select-1 mode, a register kind, up to two immediate indexes, and an optional modifier dword (none, negate, absolute value, or both). A custom-data block whose class is the immediate constant buffer is copied into a caller array. Other custom-data classes are skipped after a bounds check.

## Interpreter

`shader_vm` runs the decoded instructions against caller-owned `r`, `v`, `o`, `cb0`, `icb`, and `x` files. The ALU subset is `mov`, `add`, `mul`, `div`, `rcp`, `mad`, `dp2`, `dp3`, `dp4`, `min`, `max`, `sqrt`, `rsq`, `frc`, the four `round` forms, `ftoi`, `ftou`, `itof`, `utof`, `iadd`, `imul`, `ishl`, `ishr`, `ushr`, `and`, `or`, `xor`, `not`, the float and integer compares, `movc`, `sample`, `sample_l`, `ld`, `discard`, `ret`, and `if` / `else` / `endif` / `loop` / `endloop` / `break` / `breakc`.

Subnormal floating values are flushed to zero. Ordered float compares with NaN are false, and `ne` with NaN is true. `min` and `max` keep the non-NaN operand when only one side is NaN. Saturate clamps a floating result to 0..1 and turns NaN into 0. Integer ops use the raw 32-bit pattern. `sample` and `sample_l` read mip 0 through the reference executor's point/bilinear sampler. `ld` fetches an integer texel. A relative index or an unknown opcode is an error. Each executed instruction spends one unit of budget; when the budget is gone the call returns an error instead of looping.

`exp` and `log` are base-2. `sincos` writes sine to the first destination and cosine to the second. `sample`, `sample_l`, `sample_b`, and `ld` select `t0`..`t3` and `s0`..`s3`. A slot at or above 4, or a slot that was not bound, is an error. `sample_b` adds its bias on top of the computed LOD. Constant buffers are `cb0`..`cb3`. Varyings are `o0`..`o7`: `o0` is clip position and `o1`..`o7` are interpolated with `1/w` into pixel-shader `v1`..`v7`. An output or input index past 7 is an error. Stencil (records 27 and 28) applies only to D24S8.

Indexed draws, scissor rectangles, and the constant blend color are command-stream records 31 through 34 in [UMD_CMDSTREAM.md](UMD_CMDSTREAM.md), not DXBC opcodes. Records 35 and 36 are instanced draws. Record 37 is a constant depth bias. Records 38 through 41 clear, resolve, and build mips on the caller surface. Record 42 dispatches a compute shader. Record 25 binds a container: stage 0 is the vertex shader, stage 1 is the pixel shader, and stage 2 is the compute shader. Records 29 and 30 bind texture and sampler slots. The vertex shader sees `v0` as NDC position and `v1` as UV. `v2.x` is the current instance id as a finite float (`start instance + i`, or 0 when the draw is not instanced). `o0` of the pixel shader is the color.

**[V]** `sample`, `sample_l`, `sample_b`, and `ld` read mip 0 through the reference sampler unless a sampler or resource record selects otherwise. `sample_l` uses the explicit LOD. `sample_b` adds its bias to the LOD from the texture-coordinate derivatives. LOD is `log2` of the longer screen-space axis, or the shorter axis when the filter is the bounded anisotropic mode. Address modes are wrap, clamp, mirror, and border. sRGB resources decode RGB with the public sRGB curve and leave alpha linear. `resinfo` (opcode 61) writes the mip width, height, 1, and mip count as unsigned bits. The interpreter stops after 4096 steps. A `cs_5_0` program may declare `dcl_thread_group` (opcode 155, three unsigned dimensions). The host interpreter runs at most 64 invocations, one thread at a time. `v0.xyz` holds the group-thread id and `v1.xyz` holds the group id, both as raw unsigned bits. Raw and structured UAV loads and stores (opcodes 165 through 168) and the atomic subset `and`, `or`, `xor`, `iadd`, `umax`, `umin`, plus immediate `iadd` (opcodes 169, 170, 171, 173, 176, 177, and 180) read and write one caller UAV. Stride 0 is raw byte addressing. `sync` (opcode 190) requires a non-zero flag in bits 11..14 and is a sequencing point in this sequential interpreter. These numbers follow the public `d3d11TokenizedProgramFormat.hpp` enumerator and are **NOT-GPU-VERIFIED**. Create-shader entry points stay `E_NOTIMPL`.
