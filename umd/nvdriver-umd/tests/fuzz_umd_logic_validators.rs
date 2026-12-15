//! Deterministic fuzz for the UMD D3D11 logic validators that had no
//! fuzz target yet (evidence `[V]`, offline only):
//! `query_format` totality over the DXGI format domain,
//! `multisample_quality_levels` against a `query_format`-derived
//! oracle, `counter_info` / `check_counter_hresult`,
//! `private_object_bytes` invariants, `validate_resource` (shape
//! refusals are `E_INVALIDARG` before any format logic, capability
//! refusals are `DXGI_ERROR_UNSUPPORTED`, legal shapes are `S_OK`),
//! and `validate_create_resource_header` early gates plus its
//! documented max-size mapping.
//!
//! Style matches the other suites: fixed xorshift seeds, no external
//! crates, bounded iterations, public APIs only.

use nvdriver_umd64::abi::{DXGI_ERROR_UNSUPPORTED, E_INVALIDARG, S_OK};
use nvdriver_umd64::logic::{
    check_counter_hresult, counter_info, multisample_quality_levels, private_object_bytes,
    query_format, validate_create_resource_header, validate_resource, CreateResourceHeader,
    FormatQuery, MsaaQuery, ResourceDesc, ResourceDimension,
};
use nvdriver_umd64::logic::{
    blend_state_private_bytes, command_list_private_bytes, deferred_context_private_bytes,
    depth_stencil_state_private_bytes, depth_stencil_view_private_bytes, device_private_bytes,
    element_layout_private_bytes, geometry_shader_stream_out_private_bytes,
    opened_resource_private_bytes, query_private_bytes, rasterizer_state_private_bytes,
    render_target_view_private_bytes, resource_private_bytes, sampler_private_bytes,
    shader_private_bytes, shader_resource_view_private_bytes, tessellation_shader_private_bytes,
    unordered_access_view_private_bytes,
};
use nvdriver_umd64::logic::{
    FORMAT_BACK_BUFFER_CAST, FORMAT_BLENDABLE, FORMAT_BUFFER, FORMAT_CAST_WITHIN_BIT_LAYOUT,
    FORMAT_CPU_LOCKABLE, FORMAT_DEPTH_STENCIL, FORMAT_DISPLAY, FORMAT_IA_INDEX_BUFFER,
    FORMAT_IA_VERTEX_BUFFER, FORMAT_MIP, FORMAT_MIP_AUTOGEN, FORMAT_MULTISAMPLE_LOAD,
    FORMAT_MULTISAMPLE_RENDERTARGET, FORMAT_MULTISAMPLE_RESOLVE, FORMAT_RENDER_TARGET,
    FORMAT_SHADER_GATHER, FORMAT_SHADER_LOAD, FORMAT_SHADER_SAMPLE,
    FORMAT_SHADER_SAMPLE_COMPARISON, FORMAT_SO_BUFFER, FORMAT_TEXTURE1D, FORMAT_TEXTURE2D,
    FORMAT_TEXTURE3D, FORMAT_TEXTURECUBE,
};

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
    fn u32v(&mut self) -> u32 {
        self.next_u64() as u32
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
}

const SUPPORTED: [u32; 25] = [
    10, 24, 28, 29, 40, 41, 45, 49, 61, 71, 72, 74, 75, 77, 78, 80, 81, 83, 84, 87, 91, 95, 96, 98,
    99,
];

#[test]
fn fuzz_query_format_totality() {
    let known_bits = FORMAT_BUFFER
        | FORMAT_IA_VERTEX_BUFFER
        | FORMAT_IA_INDEX_BUFFER
        | FORMAT_SO_BUFFER
        | FORMAT_TEXTURE1D
        | FORMAT_TEXTURE2D
        | FORMAT_TEXTURE3D
        | FORMAT_TEXTURECUBE
        | FORMAT_SHADER_LOAD
        | FORMAT_SHADER_SAMPLE
        | FORMAT_SHADER_SAMPLE_COMPARISON
        | FORMAT_MIP
        | FORMAT_MIP_AUTOGEN
        | FORMAT_RENDER_TARGET
        | FORMAT_BLENDABLE
        | FORMAT_DEPTH_STENCIL
        | FORMAT_CPU_LOCKABLE
        | FORMAT_MULTISAMPLE_RESOLVE
        | FORMAT_DISPLAY
        | FORMAT_CAST_WITHIN_BIT_LAYOUT
        | FORMAT_MULTISAMPLE_RENDERTARGET
        | FORMAT_MULTISAMPLE_LOAD
        | FORMAT_SHADER_GATHER
        | FORMAT_BACK_BUFFER_CAST;
    let check = |format: u32| match query_format(format) {
        FormatQuery::DoesNotExist => {
            assert!(format == 0 || format > 99, "format {format}");
        }
        FormatQuery::Unsupported => {
            assert!((1..=99).contains(&format));
            assert!(!SUPPORTED.contains(&format), "format {format} is advertised");
        }
        FormatQuery::Supported(caps) => {
            assert!(SUPPORTED.contains(&format), "format {format} not in advertised set");
            assert_ne!(caps.mask, 0);
            assert_eq!(caps.mask & !known_bits, 0, "mask only known bits");
            assert_eq!(caps.ddi_encoding_unverified, caps.mask);
        }
    };
    for format in 0..=200u32 {
        check(format);
    }
    check(u32::MAX);
    let mut rng = XorShift::new(0xE1);
    for _ in 0..256 {
        check(rng.u32v());
    }
    // Group bit pins restated from the FL 11_0 required rows.
    let mask = |f: u32| match query_format(f) {
        FormatQuery::Supported(c) => c.mask,
        other => panic!("format {f} expected supported, got {other:?}"),
    };
    for f in [24u32, 28, 87] {
        let m = mask(f);
        assert_ne!(m & FORMAT_DISPLAY, 0);
        assert_ne!(m & FORMAT_RENDER_TARGET, 0);
        assert_ne!(m & FORMAT_BUFFER, 0);
        assert_ne!(m & FORMAT_BACK_BUFFER_CAST, 0);
    }
    for f in [29u32, 91] {
        let m = mask(f);
        assert_ne!(m & FORMAT_DISPLAY, 0);
        assert_eq!(m & (FORMAT_BUFFER | FORMAT_IA_VERTEX_BUFFER), 0);
    }
    let depth = mask(40);
    assert_ne!(depth & FORMAT_DEPTH_STENCIL, 0);
    assert_eq!(depth & (FORMAT_RENDER_TARGET | FORMAT_SHADER_SAMPLE | FORMAT_DISPLAY), 0);
    let bc = mask(98);
    assert_ne!(bc & FORMAT_TEXTURE2D, 0);
    assert_eq!(bc & (FORMAT_TEXTURE1D | FORMAT_RENDER_TARGET | FORMAT_DISPLAY), 0);
    let r8 = mask(61);
    assert_eq!(r8 & FORMAT_DISPLAY, 0);
    assert_ne!(r8 & FORMAT_RENDER_TARGET, 0);
}

#[test]
fn fuzz_multisample_quality_levels_oracle() {
    let formats = [0u32, 1, 2, 10, 24, 28, 29, 40, 41, 45, 49, 61, 71, 87, 91, 98, 99, 100, u32::MAX];
    let samples = [0u32, 1, 2, 3, 4, 5, 8, 16, 32, 33, 100, u32::MAX];
    for &f in &formats {
        for &s in &samples {
            let want = if f == 0 || f > 99 {
                MsaaQuery::FormatDoesNotExist
            } else if s == 0 || s > 32 {
                MsaaQuery::Levels(0)
            } else if s == 1 {
                MsaaQuery::Levels(1)
            } else if s == 4 || s == 8 {
                let msaa = match query_format(f) {
                    FormatQuery::Supported(c) => c.mask & FORMAT_MULTISAMPLE_RENDERTARGET != 0,
                    _ => false,
                };
                MsaaQuery::Levels(if msaa { 1 } else { 0 })
            } else {
                MsaaQuery::Levels(0)
            };
            assert_eq!(multisample_quality_levels(f, s), want, "f={f} s={s}");
        }
    }
    // Pinned spot values (incl. the DEPTH-row 8x case).
    assert_eq!(multisample_quality_levels(87, 4), MsaaQuery::Levels(1));
    assert_eq!(multisample_quality_levels(87, 2), MsaaQuery::Levels(0));
    assert_eq!(multisample_quality_levels(71, 4), MsaaQuery::Levels(0));
    assert_eq!(multisample_quality_levels(40, 8), MsaaQuery::Levels(1));
    assert_eq!(multisample_quality_levels(999, 1), MsaaQuery::FormatDoesNotExist);
}

#[test]
fn fuzz_counters_and_private_bytes() {
    assert_eq!(
        counter_info(),
        logic_counter_info_zero()
    );
    assert_eq!(check_counter_hresult(), DXGI_ERROR_UNSUPPORTED);
    let all = private_object_bytes();
    assert_eq!(all.len(), 18);
    let fns = [
        device_private_bytes(),
        resource_private_bytes(),
        opened_resource_private_bytes(),
        shader_resource_view_private_bytes(),
        render_target_view_private_bytes(),
        depth_stencil_view_private_bytes(),
        unordered_access_view_private_bytes(),
        element_layout_private_bytes(),
        blend_state_private_bytes(),
        depth_stencil_state_private_bytes(),
        rasterizer_state_private_bytes(),
        sampler_private_bytes(),
        query_private_bytes(),
        shader_private_bytes(),
        tessellation_shader_private_bytes(),
        geometry_shader_stream_out_private_bytes(),
        deferred_context_private_bytes(),
        command_list_private_bytes(),
    ];
    assert_eq!(all, fns, "array mirrors the individual size fns in order");
    for (i, &b) in all.iter().enumerate() {
        assert_ne!(b, 0, "entry {i}");
        assert_eq!(b % 16, 0, "entry {i} 16-byte aligned");
    }
    assert!(geometry_shader_stream_out_private_bytes() > shader_private_bytes());
    assert_eq!(opened_resource_private_bytes(), resource_private_bytes());
    assert_eq!(tessellation_shader_private_bytes(), shader_private_bytes());
    // View/state families share their backing structs.
    assert_eq!(shader_resource_view_private_bytes(), render_target_view_private_bytes());
    assert_eq!(blend_state_private_bytes(), sampler_private_bytes());
    assert_eq!(blend_state_private_bytes(), command_list_private_bytes());
}

const BIND_VB: u32 = 0x1;
const BIND_CB: u32 = 0x4;
const BIND_SR: u32 = 0x8;
const BIND_RT: u32 = 0x20;
const BIND_DS: u32 = 0x40;
const BIND_UAV: u32 = 0x80;

fn desc(dim: ResourceDimension) -> ResourceDesc {
    ResourceDesc {
        dimension: dim,
        format: 28,
        width: 16,
        height: 16,
        depth_or_array: 1,
        mip_levels: 1,
        bind_flags: BIND_SR,
        sample_count: 1,
    }
}

#[test]
fn fuzz_validate_resource_shape_refusals() {
    let mut rng = XorShift::new(0xE2);
    // Every shape refusal below returns E_INVALIDARG regardless of the
    // remaining fields (shape gate runs before format logic), over
    // randomized other fields incl. format 0 / >99 / unsupported.
    let dims = [
        ResourceDimension::Buffer,
        ResourceDimension::Texture1D,
        ResourceDimension::Texture2D,
        ResourceDimension::Texture3D,
        ResourceDimension::TextureCube,
    ];
    for _ in 0..256 {
        let mut d = desc(dims[rng.below(dims.len())]);
        d.format = [0, 2, 28, 99, 100, u32::MAX][rng.below(6)];
        d.width = 16;
        d.height = 16;
        d.depth_or_array = 1;
        d.mip_levels = 1;
        d.bind_flags = BIND_SR;
        d.sample_count = 1;
        // Baseline mutations per case (exactly one illegal aspect):
        let case = rng.below(12);
        match case {
            0 => d.bind_flags |= 0x100,                    // unknown bind bit
            1 => d.bind_flags = BIND_RT | BIND_DS,         // RT+DS together
            2 => d.sample_count = 0,
            3 => d.sample_count = 33,
            4 => {
                d.dimension = ResourceDimension::Texture2D;
                d.width = 0;
            }
            5 => {
                d.dimension = ResourceDimension::Texture2D;
                d.width = 16385; // > MAX_TEXTURE_2D
            }
            6 => {
                d.dimension = ResourceDimension::Buffer;
                d.height = 2;
            }
            7 => {
                d.dimension = ResourceDimension::Buffer;
                d.mip_levels = 2;
            }
            8 => {
                d.dimension = ResourceDimension::Texture1D;
                d.height = 2;
            }
            9 => {
                d.dimension = ResourceDimension::TextureCube;
                d.height = 32; // width != height
            }
            10 => {
                d.dimension = ResourceDimension::TextureCube;
                d.height = d.width;
                d.depth_or_array = 7; // not a multiple of 6
            }
            _ => {
                d.dimension = ResourceDimension::Texture2D;
                d.width = 8;
                d.height = 8;
                d.mip_levels = 5; // full chain for 8 is 4
            }
        }
        assert_eq!(validate_resource(&d), E_INVALIDARG, "case {case} desc {d:?}");
    }
    // Buffer-only binds on textures refuse (shape), RT/DS on buffers too.
    for dim in [ResourceDimension::Texture1D, ResourceDimension::Texture2D, ResourceDimension::Texture3D, ResourceDimension::TextureCube] {
        let mut d = desc(dim);
        if dim == ResourceDimension::TextureCube {
            d.width = 16;
            d.height = 16;
            d.depth_or_array = 6;
        }
        d.bind_flags = BIND_VB;
        assert_eq!(validate_resource(&d), E_INVALIDARG, "{dim:?} VB bind");
    }
    let mut buf = desc(ResourceDimension::Buffer);
    buf.height = 1;
    buf.bind_flags = BIND_RT;
    assert_eq!(validate_resource(&buf), E_INVALIDARG);
    // Constant-buffer byte lane: misaligned or >4096 elements refuses.
    let mut cb = desc(ResourceDimension::Buffer);
    cb.height = 1;
    cb.bind_flags = BIND_CB;
    cb.width = 24; // not a multiple of 16
    assert_eq!(validate_resource(&cb), E_INVALIDARG);
    cb.width = 16 * 4097;
    assert_eq!(validate_resource(&cb), E_INVALIDARG);
    cb.width = 16 * 4096;
    assert_eq!(validate_resource(&cb), S_OK, "max constant buffer, format0 path off (fmt 28)");
    cb.format = 0;
    assert_eq!(validate_resource(&cb), S_OK, "format 0 constant-buffer-only");
    cb.bind_flags = BIND_VB;
    assert_eq!(validate_resource(&cb), E_INVALIDARG, "format 0 requires CB-only");
    let mut bad_fmt = desc(ResourceDimension::Texture2D);
    bad_fmt.format = 100;
    assert_eq!(validate_resource(&bad_fmt), E_INVALIDARG);
}

#[test]
fn fuzz_validate_resource_capability_and_legal() {
    // Legal shapes with advertised formats: S_OK.
    let mut legal: Vec<ResourceDesc> = Vec::new();
    let mut b = desc(ResourceDimension::Buffer);
    b.height = 1;
    b.bind_flags = BIND_VB;
    legal.push(b);
    let mut t2 = desc(ResourceDimension::Texture2D);
    t2.bind_flags = BIND_RT | BIND_SR;
    legal.push(t2);
    let mut ds = desc(ResourceDimension::Texture2D);
    ds.format = 40;
    ds.bind_flags = BIND_DS;
    legal.push(ds);
    let mut bc = desc(ResourceDimension::Texture2D);
    bc.format = 98;
    bc.bind_flags = BIND_SR;
    legal.push(bc);
    let mut t1 = desc(ResourceDimension::Texture1D);
    t1.height = 1;
    legal.push(t1);
    let mut cube = desc(ResourceDimension::TextureCube);
    cube.depth_or_array = 6;
    legal.push(cube);
    let mut mip0 = desc(ResourceDimension::Texture2D);
    mip0.mip_levels = 0; // full chain for 16x16 = 5, accepted
    legal.push(mip0);
    for d in &legal {
        assert_eq!(validate_resource(d), S_OK, "{d:?}");
    }
    // Legal shapes whose format/caps cannot serve them: UNSUPPORTED.
    let mut unsup: Vec<ResourceDesc> = Vec::new();
    let mut f2 = desc(ResourceDimension::Texture2D);
    f2.format = 2; // inside 1..=99 but not advertised
    unsup.push(f2);
    let mut nodr = desc(ResourceDimension::Texture2D);
    nodr.format = 40; // DEPTH row has no render-target bit
    nodr.bind_flags = BIND_RT;
    unsup.push(nodr);
    let mut uav = desc(ResourceDimension::Texture2D);
    uav.bind_flags = BIND_UAV; // UAV always unsupported here
    unsup.push(uav);
    let mut bcrt = desc(ResourceDimension::Texture2D);
    bcrt.format = 98; // BC row has no RT bit
    bcrt.bind_flags = BIND_RT;
    unsup.push(bcrt);
    let mut msaa = desc(ResourceDimension::Texture2D);
    msaa.format = 98; // BC: no MSAA levels at 4x
    msaa.sample_count = 4;
    unsup.push(msaa);
    let mut nodim = desc(ResourceDimension::Buffer);
    nodim.format = 40; // DEPTH row has no BUFFER dimension bit
    nodim.height = 1;
    nodim.bind_flags = BIND_SR;
    unsup.push(nodim);
    for d in &unsup {
        assert_eq!(validate_resource(d), DXGI_ERROR_UNSUPPORTED, "{d:?}");
    }
    // Seeded random descs from interesting-value pools: result is
    // always one of the three documented HRESULTs, deterministic.
    let mut rng = XorShift::new(0xE3);
    let dims = [
        ResourceDimension::Buffer,
        ResourceDimension::Texture1D,
        ResourceDimension::Texture2D,
        ResourceDimension::Texture3D,
        ResourceDimension::TextureCube,
    ];
    let pool = [0u32, 1, 2, 4, 6, 8, 16, 17, 255, 2048, 2049, 16384, 16385, u32::MAX];
    for _ in 0..512 {
        let pick = |rng: &mut XorShift| pool[rng.below(pool.len())];
        let d = ResourceDesc {
            dimension: dims[rng.below(dims.len())],
            format: pick(&mut rng) % 120,
            width: pick(&mut rng),
            height: pick(&mut rng),
            depth_or_array: pick(&mut rng),
            mip_levels: rng.below(20) as u32,
            bind_flags: rng.u32v() & 0x1ff,
            sample_count: pick(&mut rng) % 40,
        };
        let r = validate_resource(&d);
        assert!(
            r == S_OK || r == E_INVALIDARG || r == DXGI_ERROR_UNSUPPORTED,
            "undocumented result {r:#x} for {d:?}"
        );
        assert_eq!(validate_resource(&d), r, "deterministic");
    }
}

#[test]
fn fuzz_validate_create_resource_header_gates() {
    let mut rng = XorShift::new(0xE4);
    let base = CreateResourceHeader {
        dimension: 3, // Texture2D
        format: 28,
        bind_flags: BIND_SR,
        mip_levels: 1,
        array_size: 1,
        sample_count: 1,
        mip_info_present: true,
    };
    // Early-gate oracle: no mip info / Texture3D or Buffer array != 1 /
    // unknown dimension all refuse E_INVALIDARG before shape mapping.
    for _ in 0..256 {
        let mut hdr = base;
        hdr.dimension = [0u32, 1, 2, 3, 4, 5, 6, u32::MAX][rng.below(8)];
        hdr.array_size = [0u32, 1, 2, 6, 2049][rng.below(5)];
        hdr.mip_info_present = rng.boolean();
        hdr.format = [0, 2, 28, 40, 98, 100][rng.below(6)];
        hdr.bind_flags = rng.u32v() & 0x1ff;
        hdr.mip_levels = rng.below(20) as u32;
        hdr.sample_count = [0u32, 1, 2, 4, 33][rng.below(5)];
        let r = validate_create_resource_header(&hdr);
        assert!(r == S_OK || r == E_INVALIDARG || r == DXGI_ERROR_UNSUPPORTED, "hdr {hdr:?} -> {r:#x}");
        assert_eq!(validate_create_resource_header(&hdr), r);
        let early_refuse = !hdr.mip_info_present
            || (hdr.dimension == 4 && hdr.array_size != 1)
            || (hdr.dimension == 1 && hdr.array_size != 1)
            || !(1..=5).contains(&hdr.dimension);
        if early_refuse {
            assert_eq!(r, E_INVALIDARG, "early gate hdr {hdr:?}");
        }
    }
    // No mip-info always refuses, even an otherwise legal header.
    let mut h = base;
    h.mip_info_present = false;
    assert_eq!(validate_create_resource_header(&h), E_INVALIDARG);
    // Texture3D requires array_size == 1; Buffer likewise.
    let mut h3 = base;
    h3.dimension = 4;
    h3.array_size = 2;
    assert_eq!(validate_create_resource_header(&h3), E_INVALIDARG);
    h3.array_size = 1;
    assert_eq!(validate_create_resource_header(&h3), S_OK);
    let mut hb = base;
    hb.dimension = 1;
    hb.array_size = 0;
    assert_eq!(validate_create_resource_header(&hb), E_INVALIDARG);
    // Buffer mapping: 256-byte stand-in, mip 0 promoted to 1; the
    // DDI present bit (0x80) is stripped before the API bind check.
    hb.array_size = 1;
    hb.mip_levels = 0;
    hb.bind_flags = BIND_VB | 0x80;
    assert_eq!(validate_create_resource_header(&hb), S_OK);
    hb.bind_flags = 0x80; // strips to 0: still a legal buffer shape
    assert_eq!(validate_create_resource_header(&hb), S_OK);
    // Texture2D mapping uses max texture size, so a long mip chain is
    // accepted at header level (documented UNVERIFIED gap), while an
    // array_size of 0 refuses on the depth axis.
    let mut ht = base;
    ht.mip_levels = 14;
    assert_eq!(validate_create_resource_header(&ht), S_OK);
    ht.array_size = 0;
    assert_eq!(validate_create_resource_header(&ht), E_INVALIDARG);
    ht.array_size = 2049;
    assert_eq!(validate_create_resource_header(&ht), E_INVALIDARG);
    // Unknown dimensions refuse after the mip-info gate.
    for dim in [0u32, 6, u32::MAX] {
        let mut hx = base;
        hx.dimension = dim;
        assert_eq!(validate_create_resource_header(&hx), E_INVALIDARG);
    }
}

fn logic_counter_info_zero() -> nvdriver_umd64::logic::CounterInfo {
    nvdriver_umd64::logic::CounterInfo {
        last_device_dependent_counter: 0,
        num_simultaneous_counters: 0,
        num_detectable_parallel_units: 0,
    }
}
