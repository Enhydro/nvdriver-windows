#[test]
fn stageb_w1_seat_pinned() {
    // W1 kernel I/O seat (deny-stubbed): the trait covers the pure
    // model's whole op sequence and the stub performs zero real
    // file I/O — every op denies. Real Zw* bodies land only with
    // the approved W1 commit, which must update this pin.
    assert!(
        permit_io_rs().contains("pub trait PermitFileIo"),
        "PermitFileIo trait missing"
    );
    for op in [
        "fn create_temp(",
        "fn write_all(",
        "fn flush_temp(",
        "fn rename_replace(",
        "fn read_record(",
        "fn close(",
    ] {
        assert!(permit_io_rs().contains(op), "PermitFileIo op {op} missing");
    }
    assert_eq!(
        permit_io_rs().matches("Err(PermitIoError::Denied)").count(),
        5,
        "every ops except close must deny in the stub"
    );
    for forbidden in [
        "ZwCreateFile",
        "ZwWriteFile",
        "ZwFlushFileBuffers",
        "ZwSetInformationFile",
        "MmMapIoSpace",
    ] {
        assert!(
            !permit_io_rs().contains(forbidden),
            "stub must contain no real file I/O primitive: {forbidden}"
        );
    }
}

#[test]
fn stageb_s3_identity_map_present_form_and_s5_pinned() {
    // B-review fixes:
    // 1. One explicit DXGK-handle -> planner slot/alloc-id map owns
    //    both registration binding and decode resolution; a missing
    //    mapping denies with the distinct AllocationNotMapped error.
    assert!(flip_chain_rs().contains("pub struct AllocationIdentityMap"));
    assert!(flip_chain_rs().contains("pub fn bind("));
    assert!(flip_chain_rs().contains("pub fn resolve("));
    assert!(flip_chain_rs().contains("pub fn register_buffer_with_identity("));
    assert!(flip_chain_rs().contains("pub fn unregister_buffer_with_identity("));
    assert!(flip_chain_rs().contains("AllocationNotMapped"));
    let vn = normalized_code(vblank_rs());
    assert!(vn.contains(
        "allocation_identities:nv_win_core::gpu::display::flip_chain_model::AllocationIdentityMap"
    ));
    assert!(
        vn.contains("register_buffer_with_identity("),
        "kernel register_buffer must populate the identity map atomically"
    );
    assert!(
        vn.contains("unregister_buffer_with_identity("),
        "kernel unregister_buffer must drop the identity binding"
    );
    assert!(
        vn.contains("decode_source(fc,dxgk_handleasu64,address)"),
        "SetVidPn decode must resolve the DXGK handle through the identity map"
    );
    assert!(
        vn.contains("decode_source_handle(fc,dxgk_handleasu64)"),
        "Present decode must resolve the DXGK handle through the identity map"
    );
    assert!(
        !vn.contains("decode_allocation(alloc_handle"),
        "kernel decode must never cast a raw DXGK handle into a planner alloc_id"
    );

    // 2. Present consult selects source/destination by documented
    //    present FORM (MS Learn DXGKARG_PRESENT / DXGK_ALLOCATIONLIST
    //    / DXGKDDI_PRESENT / DXGK_PRESENTFLAGS), never reads element 0,
    //    and stays observation-only under the closed gate.
    for url in [
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_present",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_allocationlist",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_present",
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_presentflags",
    ] {
        assert!(DXGK_RS.contains(url), "missing Learn citation: {url}");
    }
    let helper_at = DXGK_RS
        .find("unsafe fn s3_present_consult_source(")
        .expect("S3 present consult helper missing");
    let hr = &DXGK_RS[helper_at..];
    let he = hr.find("\n}\n").expect("helper close missing");
    let hn = normalized_code(&hr[..he]);
    assert!(present_model_rs().contains("pub const DXGK_PRESENT_SOURCE_INDEX: usize = 1;"));
    assert!(present_model_rs().contains("pub const DXGK_PRESENT_DESTINATION_INDEX: usize = 2;"));
    assert!(hn.contains("select_present_form(flags)"));
    assert!(hn.contains("form.source_index()"));
    assert!(hn.contains("form.destination_index()"));
    assert!(hn.contains("validate_present_form_handles(form,source_handle,destination_handle"));
    assert!(hn.contains("list.add(source_index*3).read_unaligned()"));
    assert!(hn.contains("list.add(destination_index*3).read_unaligned()"));
    assert!(
        !hn.contains("list.read_unaligned()"),
        "Present consult must never read element 0 as the source"
    );
    let present_at = DXGK_RS
        .find("fn dxgk_ddi_present(")
        .expect("Present handler missing");
    let pr = &DXGK_RS[present_at..];
    let pe = pr.find("\n}\n").expect("Present handler close missing");
    let pn = normalized_code(&pr[..pe]);
    assert!(pn.contains("s3_present_consult_source(&ctx.vblank_chain,args)"));
    assert!(pn.contains("consult_gate6(nv_win_core::hw_gate::Gate6Stage::FlipChain)"));
    for forbidden in [
        "submit_flip(",
        "note_flip(",
        "register_buffer(",
        "program_and_ack_head(",
    ] {
        assert!(
            !pn.contains(forbidden),
            "Present S3 consult must stay observation-only: {forbidden}"
        );
    }
    assert!(
        present_gate_rs().contains("self.optin.consult_gate6(requested)")
            && optin_state_rs().contains("opt_in_present: false,"),
        "present gate must stay closed (deny-by-default OptInState)"
    );

    // 3. S5 QueryCurrentFence uses an exact per-adapter tracker over
    //    every logged changing field, not a single-key function-static.
    let query_at = DXGK_RS
        .find("fn dxgk_ddi_query_current_fence(")
        .expect("QueryCurrentFence missing");
    let qr = &DXGK_RS[query_at..];
    let qe = qr.find("\n}\n").expect("QueryCurrentFence close missing");
    let qn = normalized_code(&qr[..qe]);
    assert!(qn.contains("observe_qcf_flip(&mutctx.vblank_chain,completed,arg.node_ordinal)"));
    assert!(
        !qn.contains("QCFFLIP_LAST"),
        "S5 change-only key must not be a function-static"
    );
    assert!(vblank_rs().contains("qcf_flip_tracker: FlipFenceTracker"));
    assert!(vblank_rs().contains("qcf_flip_tracker.observe(next)"));
    assert!(vblank_rs().contains("FlipFenceObservation::new("));
    assert!(present_model_rs().contains("pub struct FlipFenceTracker"));
    assert!(present_model_rs().contains("pub struct FlipFenceObservation"));
}

#[test]
fn stageb_s2_handle_resolution_pinned() {
    // B §240/B §241: handle validation uses the DXGKCB_GETHANDLEDATA
    // contract (NULL return -> STATUS_INVALID_HANDLE) through a
    // non-fakeable callback resolver; the helper has zero callers so
    // the S2 path stays non-enabling.
    let dx = normalized_code(DXGK_RS);
    assert!(DXGK_RS.contains(
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkcb_gethandledata"
    ));
    assert!(DXGK_RS.contains(
        "https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkargcb_gethandledata"
    ));
    for needle in [
        "pubstructDxgkArgCbGetHandleData{pubh_object:u32,pubhandle_type:u32,pubflags:u32,}",
        "offset_of!(DxgkArgCbGetHandleData,h_object)==0",
        "offset_of!(DxgkArgCbGetHandleData,handle_type)==4",
        "offset_of!(DxgkArgCbGetHandleData,flags)==8",
        "size_of::<DxgkArgCbGetHandleData>()==12",
        "constDXGK_HANDLE_ALLOCATION:u32=1;",
        "constDXGKCB_GETHANDLEDATA_FLAG_DEVICE_SPECIFIC:u32=1;",
        "pubdxgk_cb_get_handle_data:Option<unsafeexternfn(*constDxgkArgCbGetHandleData)->Pvoid>,",
        "offset_of!(DxgkInterface,dxgk_cb_get_handle_data)==0x68",
        "letdata=unsafe{callback(&args)};",
        "ifdata.is_null(){None}else{Some(dataasusize)}",
        "ValidatedAllocHandle::validate_caller_handle(dxgk_handle,&resolver",
        "map_err(|_|NtStatus::INVALID_HANDLE.raw())",
    ] {
        assert!(
            dx.contains(needle),
            "missing handle-resolution pin: {needle}"
        );
    }
    // `unsafe fn` signature spelling after normalization.
    assert!(dx.contains("pub(crate)unsafefndxgk_validate_caller_alloc_handle("));
    assert_eq!(
        DXGK_RS
            .matches("dxgk_validate_caller_alloc_handle(")
            .count(),
        1,
        "validation helper must have zero callers (definition only; non-enabling)"
    );
    let amp = normalized_code(ampere_rs());
    assert!(
        !amp.contains("dxgk_validate_caller_alloc_handle("),
        "S2 executor must not call the validation helper directly"
    );
    // Core: nonzero alone no longer validates; NULL resolution denies.
    let scan = source_pins::source("src/nvidia/src/gpu/display/scanout_register_model/mod.rs");
    let sn = normalized_code(scan);
    assert!(sn.contains("pubtraitDxgkHandleDataResolver"));
    assert!(sn.contains("UnresolvedObject"));
    assert!(sn.contains(
        "pubfnvalidate_caller_handle<R:DxgkHandleDataResolver>(dxgk_handle:u64,resolver:&R"
    ));
    assert!(sn.contains("matchresolver.resolve_alloc_handle_data(dxgk_handle)"));
    assert!(sn.contains("Err(ValidatedAllocHandleError::UnresolvedObject)"));
    // Non-enabling S2 dispatch / gate posture unchanged by this fix.
    let disp = source_pins::source("kernel-wddm/src/gsp_session/ampere_s2_dispatch.rs");
    let dn = normalized_code(disp);
    assert!(dn.contains("consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)"));
    assert!(dn.contains("pubfnampere_s2_dispatch("));
}
