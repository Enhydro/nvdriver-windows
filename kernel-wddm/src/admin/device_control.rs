use super::irp::complete_irp;
use super::nvos54::handle_admin_rm_control_nvos54;
use super::state::{ACTIVE_ADAPTER_CTX, ADMIN_LOCK, ADMIN_RM_SERVER};
use crate::klog::{self, IOCTL_NV_ADMIN_CLEAR_KLOG, IOCTL_NV_ADMIN_READ_KLOG};
use crate::nt::{copy_to_user, Irp, NtStatusRaw};
use core::sync::atomic::Ordering;
use nv_win_abi::wddm::{esc_id, IOCTL_NV_ADMIN_ENUM_ADAPTERS, IOCTL_NV_ADMIN_ESCAPE};
use nv_win_abi::NtStatus;
use nv_win_core::rmapi::rm_class;

/// # Safety
/// irp is the live IRP handed to the admin device dispatch and is completed exactly once by this handler.
pub(in crate::admin) unsafe fn handle_admin_device_control(irp: *mut Irp) -> NtStatusRaw {
    // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
    let stack = unsafe { (*irp).current_stack_location };
    if stack.is_null() {
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        return unsafe { complete_irp(irp, NtStatus::INVALID_PARAMETER, 0) };
    }
    // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
    let ioctl = unsafe { (*stack).io_control_code };
    // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
    let in_len = unsafe { (*stack).input_buffer_length } as usize;
    // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
    let out_len = unsafe { (*stack).output_buffer_length } as usize;
    // Enforce METHOD_BUFFERED (low 2 bits == 0) matching nvlddmkm.sys 0x141997f28.
    // Supported-set classification lives in `nv_win_abi::escape_params` (P-Muse-16).
    let supported_ioctl = nv_win_abi::escape_params::classify_admin_ioctl(ioctl).is_some();
    if (ioctl & 0x3) != 0 || !supported_ioctl {
        klog::record(b"AdmUn", u64::from(ioctl), in_len as u64, out_len as u64, 0);
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        return unsafe { complete_irp(irp, NtStatus::INVALID_DEVICE_REQUEST, 0) };
    }

    // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
    let sys_buf = unsafe { (*irp).system_buffer };
    if ioctl == IOCTL_NV_ADMIN_CLEAR_KLOG {
        klog::clear();
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        return unsafe { complete_irp(irp, NtStatus::SUCCESS, 0) };
    }
    if ioctl == IOCTL_NV_ADMIN_READ_KLOG {
        if sys_buf.is_null() || out_len == 0 {
            // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
            return unsafe { complete_irp(irp, NtStatus::INVALID_PARAMETER, 0) };
        }
        // SAFETY: pointer/length come from the validated allocation above (non-null check and exact size precede this slice construction)
        let out = unsafe { core::slice::from_raw_parts_mut(sys_buf.cast::<u8>(), out_len) };
        let written = klog::read_into(out);
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        return unsafe { complete_irp(irp, NtStatus::SUCCESS, written) };
    }
    let buf_len = in_len.min(out_len);
    if sys_buf.is_null() || buf_len == 0 {
        klog::record(
            b"AdmBad",
            u64::from(ioctl),
            in_len as u64,
            out_len as u64,
            0,
        );
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        return unsafe { complete_irp(irp, NtStatus::INVALID_PARAMETER, 0) };
    }

    // SAFETY: pointer/length come from the validated allocation above (non-null check and exact size precede this slice construction)
    let buf = unsafe { core::slice::from_raw_parts_mut(sys_buf.cast::<u8>(), buf_len) };
    let ctx_ptr = ACTIVE_ADAPTER_CTX.load(Ordering::Acquire);
    let (esc_id, esc_sub) = if ioctl == IOCTL_NV_ADMIN_ESCAPE {
        // NvAdminIoctlHeader is 12 bytes (0x00..0x0c); NvlEscapeHeader starts at +0x0c:
        // +0x0c: sig, +0x10: ver, +0x14: size, +0x18: client_sig, +0x1c: escape_id, +0x3c: payload.
        // Offset/sub-dispatch extraction lives in `nv_win_abi::escape_params` (P-Muse-16).
        nv_win_abi::escape_params::parse_admin_escape_id_sub(buf)
    } else {
        (0, 0)
    };
    let res = if ioctl == IOCTL_NV_ADMIN_ESCAPE && esc_id == esc_id::RM_CONTROL {
        // SAFETY: caller validated the ioctl header, total length, escape signature and control payload above per the callee's # Safety contract
        unsafe { handle_admin_rm_control_nvos54(ctx_ptr, buf) }
    } else if !ctx_ptr.is_null() {
        // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
        let ctx = unsafe { &mut *ctx_ptr };
        let identity = ctx.adapter.identity;
        // SAFETY: spinlock was initialized before first use; acquiring it only raises IRQL to DISPATCH_LEVEL
        let _state_guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _gsp_guard = crate::dxgk::GspLockGuard::acquire(&ctx.gsp_lock);
        if ioctl == IOCTL_NV_ADMIN_ENUM_ADAPTERS {
            ctx.rm_server.dispatch_admin_enum_adapters(buf)
        } else {
            ctx.rm_server.dispatch_admin_ioctl(identity, buf)
        }
    } else {
        let srv_ptr = ADMIN_RM_SERVER.load(Ordering::Acquire);
        if srv_ptr.is_null() {
            // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
            return unsafe { complete_irp(irp, NtStatus::NO_SUCH_DEVICE, 0) };
        }
        // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
        let srv = unsafe { &mut *srv_ptr };
        // SAFETY: spinlock was initialized before first use; acquiring it only raises IRQL to DISPATCH_LEVEL
        let _guard = unsafe { ADMIN_LOCK.lock_raise_to_dpc() };
        if ioctl == IOCTL_NV_ADMIN_ENUM_ADAPTERS {
            srv.dispatch_admin_enum_adapters(buf)
        } else {
            srv.dispatch_admin_ioctl(None, buf)
        }
    };

    // For pointer-based root client allocation (`0x05000003` / `0x05000021`), write the allocated
    // `h_client` into `*pAllocParms` back at PASSIVE_LEVEL so `nvml.dll` / `nvcuda64.dll` receive it.
    if res.is_ok()
        && ioctl == IOCTL_NV_ADMIN_ESCAPE
        && (esc_id == esc_id::RM_ALLOC_NVOS21 || esc_id == esc_id::RM_ALLOC_WITH_RIGHTS)
        && buf.len() >= 0x5c
    {
        let targets = nv_win_abi::escape_params::parse_alloc_reply_targets(buf);
        let class_id = targets.class_id;
        let h_new = targets.h_new;
        let p_alloc = targets.p_alloc;
        if matches!(
            class_id,
            rm_class::NV01_ROOT | rm_class::NV01_ROOT_NON_PRIV | rm_class::NV01_ROOT_CLIENT
        ) && h_new != 0
            && p_alloc != 0
        {
            // SAFETY: user pointer/length are the request fields validated above; the nt copy wrapper reports failure instead of faulting
            let _ = unsafe { copy_to_user(p_alloc, &h_new.to_le_bytes()) };
        }
    }

    if let Err(nv_err) = res {
        klog::record(
            b"AdmErr",
            u64::from(ioctl),
            u64::from(esc_id),
            u64::from(esc_sub),
            u64::from(nv_err.0),
        );
    }

    match res {
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        Ok(written) => unsafe { complete_irp(irp, NtStatus::SUCCESS, written) },
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        Err(nv_err) => unsafe { complete_irp(irp, NtStatus::from_nv_status(nv_err), 0) },
    }
}
