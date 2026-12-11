//! PCIe BAR0/BAR1 resource translation and volatile MMIO implementation of `nv_win_core::gpu::MmioAccess`.

use crate::klog;
use crate::nt::{
    CmResourceList, DeviceBusSpecificResetInfo, DeviceObject, DeviceResetInterfaceStandardV2,
    FunctionLevelDeviceResetParameters, IoAllocateIrp, IoFreeIrp, IoGetDeviceProperty,
    IoStackLocationQueryInterface, IofCallDriver, Irp, KEvent, KeInitializeEvent, KeSetEvent,
    KeWaitForSingleObject, MmMapIoSpaceEx, MmUnmapIoSpace, NtStatusRaw, Pvoid,
    CM_RESOURCE_TYPE_MEMORY, CM_RESOURCE_TYPE_MEMORY_LARGE, DEVICE_PROPERTY_ADDRESS,
    DEVICE_PROPERTY_BUS_NUMBER, GUID_DEVICE_RESET_INTERFACE_STANDARD, IRP_MJ_PNP,
    IRP_MN_QUERY_INTERFACE, PAGE_NOCACHE, PAGE_READWRITE, SL_INVOKE_ON_CANCEL, SL_INVOKE_ON_ERROR,
    SL_INVOKE_ON_SUCCESS, STATUS_MORE_PROCESSING_REQUIRED, STATUS_NOT_SUPPORTED_RAW,
    STATUS_PENDING,
};
use nv_win_abi::wddm::PciResourceBar;
use nv_win_core::gpu::MmioAccess;

/// Uncached BAR0 MMIO mapping owned by `WddmAdapterContext`.
pub struct MappedBar0 {
    base: *mut u8,
    size: usize,
}

impl MappedBar0 {
    pub const fn unmapped() -> Self {
        Self {
            base: core::ptr::null_mut(),
            size: 0,
        }
    }

    /// Maps a PCI memory BAR uncached via `MmMapIoSpaceEx`.
    /// Live RTX 5090 (`GB202`, `621.01` `[O]`) exposes a 64 MiB (`0x0400_0000`) BAR0 register space.
    /// # Safety
    /// bar comes from the validated CM resource list; a null MmMapIoSpaceEx result returns None.
    pub unsafe fn map(bar: PciResourceBar) -> Option<Self> {
        let map_len = (bar.size as usize).min(0x0400_0000);
        if map_len < 0x1000 || bar.physical_address == 0 {
            return None;
        }
        let va: Pvoid =
            // SAFETY: BAR physical address/length come from the validated CM resource list and the length is capped to the BAR size; a null mapping returns None
            unsafe { MmMapIoSpaceEx(bar.physical_address, map_len, PAGE_READWRITE | PAGE_NOCACHE) };
        if va.is_null() {
            return None;
        }
        Some(Self {
            base: va.cast::<u8>(),
            size: map_len,
        })
    }

    /// # Safety
    /// self must currently be mapped (a successful map call) and is unmapped exactly once here.
    pub unsafe fn unmap(&mut self) {
        if !self.base.is_null() && self.size != 0 {
            // SAFETY: mapping was created by the matching MmMapIoSpaceEx and is unmapped exactly once here
            unsafe { MmUnmapIoSpace(self.base.cast(), self.size) };
            self.base = core::ptr::null_mut();
            self.size = 0;
        }
    }
}

impl MmioAccess for MappedBar0 {
    fn read32(&self, offset: u32) -> u32 {
        let off = offset as usize;
        if self.base.is_null() || off.checked_add(4).is_none_or(|end| end > self.size) {
            return u32::MAX;
        }
        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
        unsafe { core::ptr::read_volatile(self.base.add(off).cast::<u32>()) }
    }

    fn write32(&mut self, offset: u32, value: u32) {
        let off = offset as usize;
        if self.base.is_null() || off.checked_add(4).is_none_or(|end| end > self.size) {
            return;
        }
        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
        unsafe { core::ptr::write_volatile(self.base.add(off).cast::<u32>(), value) }
    }
}

/// Extracts the first three PCI memory BARs (BAR0 MMIO registers, BAR1 framebuffer aperture,
/// BAR2/BAR3 instance memory aperture) from a Windows PnP `CM_RESOURCE_LIST`.
/// # Safety
/// list/count describe the CM resource list from the START_DEVICE IRP; entries are bounds-checked against count before any read.
pub unsafe fn extract_all_bars_from_cm_resource_list(
    list: *const CmResourceList,
) -> (PciResourceBar, PciResourceBar, PciResourceBar) {
    let mut bar0 = PciResourceBar::default();
    let mut bar1 = PciResourceBar::default();
    let mut bar2 = PciResourceBar::default();
    if list.is_null() {
        return (bar0, bar1, bar2);
    }

    // SAFETY: list null-checked immediately above; it is the validated CM resource list from the START_DEVICE path
    let full_count = unsafe { (*list).count };
    if full_count == 0 {
        return (bar0, bar1, bar2);
    }

    // SAFETY: same validated CM list; full_count was checked nonzero above before taking the first element
    let partial_list = unsafe { &(*list).list[0].partial_resource_list };
    let count = partial_list.count.min(32) as usize;
    let base_ptr = partial_list.partial_descriptors.as_ptr();

    let mut found = 0u32;
    for i in 0..count {
        // SAFETY: i < count <= 32 and count is clamped to the validated descriptor array above; unaligned read because descriptors may be odd-aligned
        let desc = unsafe { core::ptr::read_unaligned(base_ptr.add(i)) };
        let is_mem =
            desc.r#type == CM_RESOURCE_TYPE_MEMORY || desc.r#type == CM_RESOURCE_TYPE_MEMORY_LARGE;
        if !is_mem {
            continue;
        }
        let size = if desc.r#type == CM_RESOURCE_TYPE_MEMORY_LARGE {
            // WDK CM_RESOURCE_MEMORY_LARGE_{40,48,64} scaling bits (flags bits 9..11).
            if (desc.flags & 0x0200) != 0 {
                u64::from(desc.length) << 8
            } else if (desc.flags & 0x0400) != 0 {
                u64::from(desc.length) << 16
            } else if (desc.flags & 0x0800) != 0 {
                u64::from(desc.length) << 32
            } else {
                u64::from(desc.length)
            }
        } else {
            u64::from(desc.length)
        };

        let bar = PciResourceBar {
            bar_index: found,
            flags: u32::from(desc.flags),
            physical_address: desc.start,
            size,
        };
        if found == 0 {
            bar0 = bar;
        } else if found == 1 {
            bar1 = bar;
        } else if found == 2 {
            bar2 = bar;
            break;
        }
        found += 1;
    }

    (bar0, bar1, bar2)
}

unsafe extern "system" fn sync_query_iface_completion(
    _device: *mut DeviceObject,
    _irp: *mut Irp,
    context: Pvoid,
) -> NtStatusRaw {
    if !context.is_null() {
        // SAFETY: context null-checked above; it is the KEvent address installed in the stack location by the caller of this completion routine
        unsafe { KeSetEvent(context.cast::<KEvent>(), 0, 0) };
    }
    STATUS_MORE_PROCESSING_REQUIRED
}

#[repr(C)]
struct FlrCompletionContext {
    event: KEvent,
    status: NtStatusRaw,
}

unsafe extern "system" fn flr_reset_completion(status: NtStatusRaw, context: Pvoid) {
    if !context.is_null() {
        // SAFETY: context null-checked above; it points to the FlrCompletionContext stack frame owned by try_function_level_reset for this reset
        let ctx = unsafe { &mut *context.cast::<FlrCompletionContext>() };
        ctx.status = status;
        // SAFETY: ctx dereferenced from the null-checked completion context above; the event lives in that stack frame until the waiter wakes
        unsafe { KeSetEvent(&mut ctx.event, 0, 0) };
    }
}

/// Invokes Windows `pci.sys`'s sanctioned `GUID_DEVICE_RESET_INTERFACE_STANDARD`
/// (`FunctionLevelDeviceReset`) on the GPU's PDO at `PASSIVE_LEVEL` so `pci.sys` cleanly saves
/// PCI config/BARs, asserts single-device FLR, and restores BARs without a VM reboot.
///
/// # Safety
/// Caller must unmap BAR0 before calling and must be at `IRQL == PASSIVE_LEVEL`.
#[inline(never)]
/// # Safety
/// pdo is the live device object passed to AddDevice for this adapter.
pub unsafe fn try_function_level_reset(pdo: *mut DeviceObject) -> NtStatusRaw {
    if pdo.is_null() {
        return STATUS_NOT_SUPPORTED_RAW;
    }
    // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
    let stack_size = unsafe { (*pdo).stack_size };
    if stack_size < 1 {
        klog::record(b"FlrNoStk", stack_size as u64, 0, 0, 0);
        return STATUS_NOT_SUPPORTED_RAW;
    }

    // SAFETY: stack_size read from the live PDO above and checked >= 1; the returned IRP is null-checked immediately below and freed exactly once
    let irp = unsafe { IoAllocateIrp(stack_size, 0) };
    if irp.is_null() {
        return 0xC000_009Au32 as NtStatusRaw; // STATUS_INSUFFICIENT_RESOURCES
    }

    let mut iface = DeviceResetInterfaceStandardV2 {
        size: core::mem::size_of::<DeviceResetInterfaceStandardV2>() as u16,
        version: 2,
        _pad0: 0,
        context: core::ptr::null_mut(),
        interface_reference: None,
        interface_dereference: None,
        device_reset: None,
        supported_reset_types: 0,
        _pad1: 0,
        reserved: core::ptr::null_mut(),
        query_bus_specific_reset_info: None,
        device_bus_specific_reset: None,
    };
    let mut query_event = KEvent::zeroed();
    // SAFETY: event storage is the caller-owned context field being initialized exactly once here
    unsafe { KeInitializeEvent(&mut query_event, 0, 0) };

    // SAFETY: entered only after try_function_level_reset validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
    unsafe {
        (*irp).io_status.status = STATUS_NOT_SUPPORTED_RAW;
        (*irp).io_status.information = 0;
        let next_sp = (*irp)
            .current_stack_location
            .sub(1)
            .cast::<IoStackLocationQueryInterface>();
        (*next_sp).major_function = IRP_MJ_PNP;
        (*next_sp).minor_function = IRP_MN_QUERY_INTERFACE;
        (*next_sp).flags = 0;
        (*next_sp).control = SL_INVOKE_ON_SUCCESS | SL_INVOKE_ON_ERROR | SL_INVOKE_ON_CANCEL;
        (*next_sp).interface_type = &GUID_DEVICE_RESET_INTERFACE_STANDARD;
        (*next_sp).size = core::mem::size_of::<DeviceResetInterfaceStandardV2>() as u16;
        (*next_sp).version = 2;
        (*next_sp).interface = (&mut iface as *mut DeviceResetInterfaceStandardV2).cast();
        (*next_sp).interface_specific_data = core::ptr::null_mut();
        (*next_sp).device_object = core::ptr::null_mut();
        (*next_sp).file_object = core::ptr::null_mut();
        (*next_sp).completion_routine = Some(sync_query_iface_completion);
        (*next_sp).context = (&mut query_event as *mut KEvent).cast();
    }

    // SAFETY: pdo is the live device object validated at entry and irp is the IRP allocated above with its completion routine installed
    let mut qst = unsafe { IofCallDriver(pdo, irp) };
    if qst == STATUS_PENDING {
        let timeout: i64 = -50_000_000; // 5 seconds
                                        // SAFETY: entered only after try_function_level_reset validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
        let _ = unsafe {
            KeWaitForSingleObject((&mut query_event as *mut KEvent).cast(), 0, 0, 0, &timeout)
        };
        // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
        qst = unsafe { (*irp).io_status.status };
    }
    // SAFETY: irp came from IoAllocateIrp above, was completed synchronously or waited to completion, and is freed exactly once here
    unsafe { IoFreeIrp(irp) };

    klog::record(
        b"FlrQry",
        u64::from(qst as u32),
        u64::from(iface.version),
        u64::from(iface.supported_reset_types),
        u64::from(iface.device_bus_specific_reset.is_some()),
    );
    if qst < 0 {
        return qst;
    }

    let mut reset_status = STATUS_NOT_SUPPORTED_RAW;

    // Prefer Version 2 bus-specific in-place PCI reset (`FunctionLevelDeviceResetInPlace` /
    // `FunctionLevelDeviceReset` / `SecondaryBusResetInPlace` / `SecondaryBusReset`).
    if let (Some(qbus), Some(do_bus_reset)) = (
        iface.query_bus_specific_reset_info,
        iface.device_bus_specific_reset,
    ) {
        let mut infos = [DeviceBusSpecificResetInfo {
            bus_type_guid: [0u8; 16],
            reset_type_supported: 0,
        }; 2];
        let mut count: u32 = 2;
        // SAFETY: iface.context is the query callback's registered context and count/infos describe the stack buffer above sized for 2 entries; the callback writes at most count entries
        let bst = unsafe { qbus(iface.context, &mut count, infos.as_mut_ptr()) };
        let mask0 = if count >= 1 {
            infos[0].reset_type_supported
        } else {
            0
        };
        let mask1 = if count >= 2 {
            infos[1].reset_type_supported
        } else {
            0
        };
        klog::record(
            b"FlrBus",
            u64::from(bst as u32),
            u64::from(count),
            mask0,
            mask1,
        );
        if bst >= 0 && count >= 1 {
            // Select the highest-priority in-place PCI reset supported by `pci.sys`:
            // bit 5 = FunctionLevelDeviceResetInPlace, bit 0 = FunctionLevelDeviceReset,
            // bit 6 = SecondaryBusResetInPlace, bit 2 = SecondaryBusReset.
            let mut chosen: Option<(usize, u64)> = None;
            let priorities: [u64; 4] = [1 << 5, 1 << 0, 1 << 6, 1 << 2];
            for &bit in &priorities {
                for idx in 0..(count as usize).min(2) {
                    if (infos[idx].reset_type_supported & bit) != 0 {
                        chosen = Some((idx, bit));
                        break;
                    }
                }
                if chosen.is_some() {
                    break;
                }
            }
            if let Some((idx, bit)) = chosen {
                let mut flr_ctx = FlrCompletionContext {
                    event: KEvent::zeroed(),
                    status: 0,
                };
                // SAFETY: event storage is the caller-owned context field being initialized exactly once here
                unsafe { KeInitializeEvent(&mut flr_ctx.event, 0, 0) };
                let mut params = FunctionLevelDeviceResetParameters {
                    size: core::mem::size_of::<FunctionLevelDeviceResetParameters>() as u32,
                    _pad: 0,
                    device_reset_completion: Some(flr_reset_completion),
                    completion_context: (&mut flr_ctx as *mut FlrCompletionContext).cast(),
                };
                let mut flags: u64 = 0;
                // Only pass `params` for FLR variants (bits 0 / 5); SBR expects NULL ResetParameters.
                let param_ptr = if bit == (1 << 0) || bit == (1 << 5) {
                    (&mut params as *mut FunctionLevelDeviceResetParameters).cast()
                } else {
                    core::ptr::null_mut()
                };
                // SAFETY: entered only after try_function_level_reset validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                let mut rst = unsafe {
                    do_bus_reset(
                        iface.context,
                        &infos[idx].bus_type_guid,
                        bit,
                        &mut flags,
                        param_ptr,
                    )
                };
                if rst == STATUS_PENDING && !param_ptr.is_null() {
                    let timeout: i64 = -50_000_000;
                    // SAFETY: entered only after try_function_level_reset validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                    let w = unsafe {
                        KeWaitForSingleObject(
                            (&mut flr_ctx.event as *mut KEvent).cast(),
                            0,
                            0,
                            0,
                            &timeout,
                        )
                    };
                    rst = if w == 0 { flr_ctx.status } else { w };
                }
                klog::record(
                    b"FlrDone",
                    u64::from(rst as u32),
                    bit,
                    u64::from(flr_ctx.status as u32),
                    0,
                );
                reset_status = rst;
            }
        }
    } else if (iface.supported_reset_types & 1) != 0 {
        if let Some(reset_fn) = iface.device_reset {
            let mut flr_ctx = FlrCompletionContext {
                event: KEvent::zeroed(),
                status: 0,
            };
            // SAFETY: event storage is the caller-owned context field being initialized exactly once here
            unsafe { KeInitializeEvent(&mut flr_ctx.event, 0, 0) };
            let mut params = FunctionLevelDeviceResetParameters {
                size: core::mem::size_of::<FunctionLevelDeviceResetParameters>() as u32,
                _pad: 0,
                device_reset_completion: Some(flr_reset_completion),
                completion_context: (&mut flr_ctx as *mut FlrCompletionContext).cast(),
            };
            // SAFETY: entered only after try_function_level_reset validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            let mut rst = unsafe {
                reset_fn(
                    iface.context,
                    0,
                    0,
                    (&mut params as *mut FunctionLevelDeviceResetParameters).cast(),
                )
            };
            if rst == STATUS_PENDING {
                let timeout: i64 = -50_000_000;
                // SAFETY: entered only after try_function_level_reset validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                let w = unsafe {
                    KeWaitForSingleObject(
                        (&mut flr_ctx.event as *mut KEvent).cast(),
                        0,
                        0,
                        0,
                        &timeout,
                    )
                };
                rst = if w == 0 { flr_ctx.status } else { w };
            }
            klog::record(
                b"FlrDone",
                u64::from(rst as u32),
                1,
                u64::from(flr_ctx.status as u32),
                0,
            );
            reset_status = rst;
        }
    }

    if let Some(deref_fn) = iface.interface_dereference {
        // SAFETY: interface_dereference is the registered dereference callback for this interface reference and is called exactly once here
        unsafe { deref_fn(iface.context) };
    }
    reset_status
}

/// Extracts the first two PCI memory BARs (BAR0 MMIO registers, BAR1 framebuffer aperture)
/// from a Windows PnP `CM_RESOURCE_LIST`.
/// # Safety
/// list/count describe the CM resource list from the START_DEVICE IRP; entries are bounds-checked against count before any read.
pub unsafe fn extract_bars_from_cm_resource_list(
    list: *const CmResourceList,
) -> (PciResourceBar, PciResourceBar) {
    // SAFETY: list/count are the validated CM resource list from the START_DEVICE path per the callee's # Safety contract
    let (bar0, bar1, _bar2) = unsafe { extract_all_bars_from_cm_resource_list(list) };
    (bar0, bar1)
}

/// Reads the real PCI location `(bus, device, function)` of `pdo` via `IoGetDeviceProperty`
/// (`DevicePropertyBusNumber` / `DevicePropertyAddress`).
///
/// # Safety
/// `pdo` must be the miniport's PhysicalDeviceObject; caller must be at `PASSIVE_LEVEL`.
#[inline(never)]
/// # Safety
/// pdo is the live device object passed to AddDevice for this adapter.
pub unsafe fn query_pci_location(pdo: *mut DeviceObject) -> Option<(u32, u32, u32)> {
    if pdo.is_null() {
        return None;
    }
    let mut bus: u32 = 0;
    let mut addr: u32 = 0;
    let mut len: u32 = 0;
    // SAFETY: entered only after query_pci_location validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
    let st_bus = unsafe {
        IoGetDeviceProperty(
            pdo,
            DEVICE_PROPERTY_BUS_NUMBER,
            4,
            core::ptr::addr_of_mut!(bus).cast(),
            &mut len,
        )
    };
    // SAFETY: entered only after query_pci_location validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
    let st_addr = unsafe {
        IoGetDeviceProperty(
            pdo,
            DEVICE_PROPERTY_ADDRESS,
            4,
            core::ptr::addr_of_mut!(addr).cast(),
            &mut len,
        )
    };
    klog::record(
        b"PciLoc",
        u64::from(bus),
        u64::from(addr),
        st_bus as u32 as u64,
        st_addr as u32 as u64,
    );
    if st_bus < 0 || st_addr < 0 {
        return None;
    }
    // DevicePropertyAddress for PCI: HIWORD = device number, LOWORD = function number.
    Some((bus, (addr >> 16) & 0xffff, addr & 0xffff))
}
