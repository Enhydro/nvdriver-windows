/*
 * Measurement-only layout probe. Not driver code. Not linked into nvdriver_umd64.
 *
 * Prints sizeof/offsetof for state-object and draw-argument records.
 * Field names are public Microsoft Learn / WDK names. No header text is copied.
 * Nothing here is a measured layout until clang-cl is run on a WDK machine.
 * VM runs are paused; this file is only the source for that later run.
 *
 * WDK 10.0.26100.0, x64, header defaults D3D11DDI_MINOR_HEADER_VERSION = 25
 * and D3D10DDI_MINOR_HEADER_VERSION = 2. Do not -D those macros.
 * winternl.h must follow windows.h so d3dumddi.h can see NTSTATUS.
 *
 * The initial-data record's public name is D3D10_DDIARG_SUBRESOURCE_UP
 * (the create-resource pInitialDataUP type). D3D10_DDI_RECT is a RECT typedef,
 * so its fields are left/top/right/bottom.
 *
 *   clang-cl /nologo /std:c17 /W3 /WX /DUNICODE /D_UNICODE ^
 *     /I"C:\Program Files (x86)\Windows Kits\10\Include\10.0.26100.0\shared" ^
 *     /I"C:\Program Files (x86)\Windows Kits\10\Include\10.0.26100.0\um" ^
 *     /I"C:\Program Files (x86)\Windows Kits\10\Include\10.0.26100.0\km" ^
 *     tools\umd_probe\state_objects_probe.c ^
 *     /Fe:tools\umd_probe\state_objects_probe.exe ^
 *     /link /SUBSYSTEM:CONSOLE ^
 *       /LIBPATH:"C:\Program Files (x86)\Windows Kits\10\Lib\10.0.26100.0\um\x64" ^
 *       /LIBPATH:"C:\Program Files (x86)\Windows Kits\10\Lib\10.0.26100.0\ucrt\x64"
 *   tools\umd_probe\state_objects_probe.exe
 *
 * Output:
 *   STRUCT <name> sizeof=0x..
 *   FIELD <name>.<member> offset=0x..
 */

#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <winternl.h>
#include <stddef.h>
#include <stdio.h>
#include <d3d10umddi.h>

static void print_size(const char *name, unsigned long long size)
{
    printf("STRUCT %s sizeof=0x%llx\n", name, size);
}

static void print_field(const char *name, const char *field, unsigned long long offset)
{
    printf("FIELD %s.%s offset=0x%llx\n", name, field, offset);
}

#define SIZEOF(type) print_size(#type, (unsigned long long)sizeof(type))
#define OFFSETOF(type, field) \
    print_field(#type, #field, (unsigned long long)offsetof(type, field))

int main(void)
{
    printf("PROBE state_objects wdk=10.0.26100.0 arch=x64\n");

    SIZEOF(D3D10DDI_MIPINFO);
    OFFSETOF(D3D10DDI_MIPINFO, TexelWidth);
    OFFSETOF(D3D10DDI_MIPINFO, TexelHeight);
    OFFSETOF(D3D10DDI_MIPINFO, TexelDepth);
    OFFSETOF(D3D10DDI_MIPINFO, PhysicalWidth);
    OFFSETOF(D3D10DDI_MIPINFO, PhysicalHeight);
    OFFSETOF(D3D10DDI_MIPINFO, PhysicalDepth);

    SIZEOF(D3D10_DDIARG_SUBRESOURCE_UP);
    OFFSETOF(D3D10_DDIARG_SUBRESOURCE_UP, pSysMem);
    OFFSETOF(D3D10_DDIARG_SUBRESOURCE_UP, SysMemPitch);
    OFFSETOF(D3D10_DDIARG_SUBRESOURCE_UP, SysMemSlicePitch);

    SIZEOF(D3D10_DDI_BLEND_DESC);
    OFFSETOF(D3D10_DDI_BLEND_DESC, AlphaToCoverageEnable);
    OFFSETOF(D3D10_DDI_BLEND_DESC, BlendEnable);
    OFFSETOF(D3D10_DDI_BLEND_DESC, SrcBlend);
    OFFSETOF(D3D10_DDI_BLEND_DESC, DestBlend);
    OFFSETOF(D3D10_DDI_BLEND_DESC, BlendOp);
    OFFSETOF(D3D10_DDI_BLEND_DESC, SrcBlendAlpha);
    OFFSETOF(D3D10_DDI_BLEND_DESC, DestBlendAlpha);
    OFFSETOF(D3D10_DDI_BLEND_DESC, BlendOpAlpha);
    OFFSETOF(D3D10_DDI_BLEND_DESC, RenderTargetWriteMask);

    SIZEOF(D3D11_1DDI_BLEND_DESC);
    OFFSETOF(D3D11_1DDI_BLEND_DESC, AlphaToCoverageEnable);
    OFFSETOF(D3D11_1DDI_BLEND_DESC, IndependentBlendEnable);
    OFFSETOF(D3D11_1DDI_BLEND_DESC, RenderTarget);

    SIZEOF(D3D10_DDI_DEPTH_STENCIL_DESC);
    OFFSETOF(D3D10_DDI_DEPTH_STENCIL_DESC, DepthEnable);
    OFFSETOF(D3D10_DDI_DEPTH_STENCIL_DESC, DepthWriteMask);
    OFFSETOF(D3D10_DDI_DEPTH_STENCIL_DESC, DepthFunc);
    OFFSETOF(D3D10_DDI_DEPTH_STENCIL_DESC, StencilEnable);
    OFFSETOF(D3D10_DDI_DEPTH_STENCIL_DESC, FrontEnable);
    OFFSETOF(D3D10_DDI_DEPTH_STENCIL_DESC, BackEnable);
    OFFSETOF(D3D10_DDI_DEPTH_STENCIL_DESC, StencilReadMask);
    OFFSETOF(D3D10_DDI_DEPTH_STENCIL_DESC, StencilWriteMask);
    OFFSETOF(D3D10_DDI_DEPTH_STENCIL_DESC, FrontFace);
    OFFSETOF(D3D10_DDI_DEPTH_STENCIL_DESC, BackFace);

    SIZEOF(D3D10_DDI_RASTERIZER_DESC);
    OFFSETOF(D3D10_DDI_RASTERIZER_DESC, FillMode);
    OFFSETOF(D3D10_DDI_RASTERIZER_DESC, CullMode);
    OFFSETOF(D3D10_DDI_RASTERIZER_DESC, FrontCounterClockwise);
    OFFSETOF(D3D10_DDI_RASTERIZER_DESC, DepthBias);
    OFFSETOF(D3D10_DDI_RASTERIZER_DESC, DepthBiasClamp);
    OFFSETOF(D3D10_DDI_RASTERIZER_DESC, SlopeScaledDepthBias);
    OFFSETOF(D3D10_DDI_RASTERIZER_DESC, DepthClipEnable);
    OFFSETOF(D3D10_DDI_RASTERIZER_DESC, ScissorEnable);
    OFFSETOF(D3D10_DDI_RASTERIZER_DESC, MultisampleEnable);
    OFFSETOF(D3D10_DDI_RASTERIZER_DESC, AntialiasedLineEnable);

    SIZEOF(D3D10_DDI_SAMPLER_DESC);
    OFFSETOF(D3D10_DDI_SAMPLER_DESC, Filter);
    OFFSETOF(D3D10_DDI_SAMPLER_DESC, AddressU);
    OFFSETOF(D3D10_DDI_SAMPLER_DESC, AddressV);
    OFFSETOF(D3D10_DDI_SAMPLER_DESC, AddressW);
    OFFSETOF(D3D10_DDI_SAMPLER_DESC, MipLODBias);
    OFFSETOF(D3D10_DDI_SAMPLER_DESC, MaxAnisotropy);
    OFFSETOF(D3D10_DDI_SAMPLER_DESC, ComparisonFunc);
    OFFSETOF(D3D10_DDI_SAMPLER_DESC, BorderColor);
    OFFSETOF(D3D10_DDI_SAMPLER_DESC, MinLOD);
    OFFSETOF(D3D10_DDI_SAMPLER_DESC, MaxLOD);

    SIZEOF(D3D10DDIARG_CREATEELEMENTLAYOUT);
    OFFSETOF(D3D10DDIARG_CREATEELEMENTLAYOUT, pVertexElements);
    OFFSETOF(D3D10DDIARG_CREATEELEMENTLAYOUT, NumElements);

    SIZEOF(D3D10DDIARG_INPUT_ELEMENT_DESC);
    OFFSETOF(D3D10DDIARG_INPUT_ELEMENT_DESC, InputSlot);
    OFFSETOF(D3D10DDIARG_INPUT_ELEMENT_DESC, AlignedByteOffset);
    OFFSETOF(D3D10DDIARG_INPUT_ELEMENT_DESC, Format);
    OFFSETOF(D3D10DDIARG_INPUT_ELEMENT_DESC, InputSlotClass);
    OFFSETOF(D3D10DDIARG_INPUT_ELEMENT_DESC, InstanceDataStepRate);
    OFFSETOF(D3D10DDIARG_INPUT_ELEMENT_DESC, InputRegister);

    SIZEOF(D3D10DDIARG_STAGE_IO_SIGNATURES);
    OFFSETOF(D3D10DDIARG_STAGE_IO_SIGNATURES, pInputSignature);
    OFFSETOF(D3D10DDIARG_STAGE_IO_SIGNATURES, NumInputSignatureEntries);
    OFFSETOF(D3D10DDIARG_STAGE_IO_SIGNATURES, pOutputSignature);
    OFFSETOF(D3D10DDIARG_STAGE_IO_SIGNATURES, NumOutputSignatureEntries);

    SIZEOF(D3D10DDIARG_SIGNATURE_ENTRY);
    OFFSETOF(D3D10DDIARG_SIGNATURE_ENTRY, SystemValue);
    OFFSETOF(D3D10DDIARG_SIGNATURE_ENTRY, Register);
    OFFSETOF(D3D10DDIARG_SIGNATURE_ENTRY, Mask);

    SIZEOF(D3D10DDIARG_CREATEQUERY);
    OFFSETOF(D3D10DDIARG_CREATEQUERY, Query);
    OFFSETOF(D3D10DDIARG_CREATEQUERY, MiscFlags);

    SIZEOF(D3D11DDIARG_CREATEDEFERREDCONTEXT);
    OFFSETOF(D3D11DDIARG_CREATEDEFERREDCONTEXT, hDrvContext);
    OFFSETOF(D3D11DDIARG_CREATEDEFERREDCONTEXT, hRTDeferredContext);
    OFFSETOF(D3D11DDIARG_CREATEDEFERREDCONTEXT, p11DeviceFuncs);
    OFFSETOF(D3D11DDIARG_CREATEDEFERREDCONTEXT, Flags);

    SIZEOF(D3D10DDI_VIEWPORT);
    OFFSETOF(D3D10DDI_VIEWPORT, TopLeftX);
    OFFSETOF(D3D10DDI_VIEWPORT, TopLeftY);
    OFFSETOF(D3D10DDI_VIEWPORT, Width);
    OFFSETOF(D3D10DDI_VIEWPORT, Height);
    OFFSETOF(D3D10DDI_VIEWPORT, MinDepth);
    OFFSETOF(D3D10DDI_VIEWPORT, MaxDepth);

    SIZEOF(D3D10_DDI_RECT);
    OFFSETOF(D3D10_DDI_RECT, left);
    OFFSETOF(D3D10_DDI_RECT, top);
    OFFSETOF(D3D10_DDI_RECT, right);
    OFFSETOF(D3D10_DDI_RECT, bottom);

    SIZEOF(D3D10DDIARG_CREATEGEOMETRYSHADERWITHSTREAMOUTPUT);
    OFFSETOF(D3D10DDIARG_CREATEGEOMETRYSHADERWITHSTREAMOUTPUT, pShaderCode);
    OFFSETOF(D3D10DDIARG_CREATEGEOMETRYSHADERWITHSTREAMOUTPUT, pOutputStreamDecl);
    OFFSETOF(D3D10DDIARG_CREATEGEOMETRYSHADERWITHSTREAMOUTPUT, NumEntries);
    OFFSETOF(D3D10DDIARG_CREATEGEOMETRYSHADERWITHSTREAMOUTPUT, pBufferStrides);
    OFFSETOF(D3D10DDIARG_CREATEGEOMETRYSHADERWITHSTREAMOUTPUT, NumStrides);
    OFFSETOF(D3D10DDIARG_CREATEGEOMETRYSHADERWITHSTREAMOUTPUT, RasterizedStream);

    fflush(stdout);
    return 0;
}
