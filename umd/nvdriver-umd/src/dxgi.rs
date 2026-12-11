use crate::abi::*;

unsafe extern "system" fn dxgi_stub() -> usize {
    E_NOTIMPL as u32 as usize
}

/// Fill the seven-slot base function table.
#[cfg(test)]
pub(crate) unsafe fn fill_dxgi_base(table: *mut DxgiBaseFunctions) {
    if table.is_null() {
        return;
    }
    unsafe {
        table.write(DxgiBaseFunctions {
            pfnPresent: crate::ddi_state::dxgi_present as *const () as DdiFn,
            pfnGetGammaCaps: dxgi_stub as *const () as DdiFn,
            pfnSetDisplayMode: dxgi_stub as *const () as DdiFn,
            pfnSetResourcePriority: dxgi_stub as *const () as DdiFn,
            pfnQueryResourceResidency: dxgi_stub as *const () as DdiFn,
            pfnRotateResourceIdentities: dxgi_stub as *const () as DdiFn,
            pfnBlt: dxgi_stub as *const () as DdiFn,
        })
    };
}

/// Fill the measured 18-slot DXGI 1.3 function table.
pub(crate) unsafe fn fill_dxgi13(table: *mut Dxgi13Functions) {
    if table.is_null() {
        return;
    }
    unsafe {
        table.write(Dxgi13Functions {
            pfnPresent: crate::ddi_state::dxgi_present as *const () as DdiFn,
            pfnGetGammaCaps: dxgi_stub as *const () as DdiFn,
            pfnSetDisplayMode: dxgi_stub as *const () as DdiFn,
            pfnSetResourcePriority: dxgi_stub as *const () as DdiFn,
            pfnQueryResourceResidency: dxgi_stub as *const () as DdiFn,
            pfnRotateResourceIdentities: dxgi_stub as *const () as DdiFn,
            pfnBlt: dxgi_stub as *const () as DdiFn,
            pfnResolveSharedResource: dxgi_stub as *const () as DdiFn,
            pfnBlt1: dxgi_stub as *const () as DdiFn,
            pfnOfferResources: dxgi_stub as *const () as DdiFn,
            pfnReclaimResources: dxgi_stub as *const () as DdiFn,
            pfnGetMultiplaneOverlayCaps: dxgi_stub as *const () as DdiFn,
            pfnGetMultiplaneOverlayGroupCaps: dxgi_stub as *const () as DdiFn,
            pfnReserved1: dxgi_stub as *const () as DdiFn,
            pfnPresentMultiplaneOverlay: dxgi_stub as *const () as DdiFn,
            pfnReserved2: dxgi_stub as *const () as DdiFn,
            pfnPresent1: dxgi_stub as *const () as DdiFn,
            pfnCheckPresentDurationSupport: dxgi_stub as *const () as DdiFn,
        })
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_dxgi_table_shapes_are_fully_populated() {
        let mut base = core::mem::MaybeUninit::<DxgiBaseFunctions>::uninit();
        unsafe { fill_dxgi_base(base.as_mut_ptr()) };
        let base = unsafe { base.assume_init() };
        assert!(unsafe {
            core::slice::from_raw_parts((&base as *const DxgiBaseFunctions).cast::<DdiFn>(), 7)
        }
        .iter()
        .all(|pointer| !pointer.is_null()));
        let mut v13 = core::mem::MaybeUninit::<Dxgi13Functions>::uninit();
        unsafe { fill_dxgi13(v13.as_mut_ptr()) };
        let v13 = unsafe { v13.assume_init() };
        assert!(unsafe {
            core::slice::from_raw_parts((&v13 as *const Dxgi13Functions).cast::<DdiFn>(), 18)
        }
        .iter()
        .all(|pointer| !pointer.is_null()));
    }
}
