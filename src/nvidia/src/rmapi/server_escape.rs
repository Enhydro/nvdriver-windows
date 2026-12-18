use super::controls;
use super::server::RmServer;
use crate::gpu::ProbedIdentity;
use nv_win_abi::wddm::esc_id;
use nv_win_abi::wddm::CommonProcessAdapterInfo;
use nv_win_abi::wddm::EscapeCategory;
use nv_win_abi::wddm::KmdCudaP2pCaps;
use nv_win_abi::wddm::KmdCudaSyncObj;
use nv_win_abi::wddm::KmdNvmlTelemetry;
use nv_win_abi::wddm::KmdNvmlUtilization;
use nv_win_abi::wddm::KmdVramMemoryInfo;
use nv_win_abi::wddm::NvlEscapeHeader;
use nv_win_abi::wddm::RmAlloc21;
use nv_win_abi::wddm::RmDupObject;
use nv_win_abi::wddm::NVL_ESC_HEADER_BYTES;
use nv_win_abi::wddm::NVL_ESC_STATUS_SUCCESS;
use nv_win_abi::NvStatus;
use nv_win_abi::RmAlloc;
use nv_win_abi::RmControl;
use nv_win_abi::RmFree;
use nv_win_abi::Wire;

impl RmServer {
    #[inline(never)]
    fn handle_kmd_or_common_escape(
        &mut self,
        escape_id: u32,
        identity: Option<ProbedIdentity>,
        payload: &mut [u8],
    ) -> Result<(), NvStatus> {
        let chip_id = identity.map_or(0x1b2, |id| id.boot_id.chip_id);
        match escape_id {
            esc_id::KMD_GET_VRAM_MEMORY_INFO => {
                if payload.len() < KmdVramMemoryInfo::SIZE {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                // Live-verified [O] on RTX 5090 stock 621.01 (KiB counters):
                let total_kb = (self.vram_total >> 10) as u32;
                let reserved_kb = 420u32 * 1024;
                let usable_kb = total_kb.saturating_sub(reserved_kb);
                let used_kb = (self.vram_used >> 10) as u32;
                let free_kb = usable_kb.saturating_sub(used_kb);
                let mem = KmdVramMemoryInfo {
                    total_vram_kb: total_kb,
                    usable_vram_kb: usable_kb,
                    free_vram_kb: free_kb,
                    reserved0: 0,
                    shared_sysmem_kb: 8 * 1024 * 1024, // 8 GiB baseline shared sysmem
                    reserved1: [0; 4],
                };
                mem.encode(&mut payload[..KmdVramMemoryInfo::SIZE])
                    .map_err(|_| NvStatus::INVALID_ARGUMENT)
            }
            esc_id::KMD_QUERY_FEATURE_MASK => {
                if payload.len() < 4 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                payload[0..4]
                    .copy_from_slice(&controls::SYSTEM_FEATURES_UNLOCKED_MASK.to_le_bytes());
                Ok(())
            }
            esc_id::KMD_GET_REGISTRY_DWORD => {
                // `0x0100_0077` (0x3c B, NVDX) maps the GPU USERMODE PTIMER MMIO page into
                // user-mode VA at `buf+0x34..0x3c` (`payload[4..12]`). Returning NOT_SUPPORTED
                // cleanly triggers `nvwgf2umx`'s NULL-safe fallback instead of dereferencing
                // an invalid pointer at `+0x400`/`+0x410` during `ExecuteCommandLists`.
                if payload.len() >= 12 {
                    payload[4..12].fill(0);
                }
                Ok(())
            }
            esc_id::KMD_QUERY_REBAR_STATE | esc_id::KMD_QUERY_WDDM_CAPS => {
                if payload.len() < 4 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                payload[0..4].copy_from_slice(&1u32.to_le_bytes());
                Ok(())
            }
            esc_id::KMD_QUERY_NVENC_CAPS => {
                if payload.len() < 4 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                payload[0..4].copy_from_slice(&controls::NVENC_SESSIONS_UNLIMITED.to_le_bytes());
                Ok(())
            }
            esc_id::KMD_QUERY_TCC_MODE | esc_id::KMD_NVML_QUERY_POWER_STATE => {
                payload.fill(0);
                if !payload.is_empty() {
                    payload[0] = 1; // D0 / WDDM active
                }
                Ok(())
            }
            esc_id::KMD_CUDA_INIT_ADAPTER
            | esc_id::KMD_CUDA_QUERY_GPU_VA_CAPS
            | esc_id::KMD_CUDA_FREE_SYNC_OBJ
            | esc_id::KMD_CUDA_SET_CONTEXT_ATTR
            | esc_id::KMD_CUDA_QUERY_ENGINE_CAPS
            | esc_id::KMD_CUDA_RESERVE_VA
            | esc_id::KMD_CUDA_BATCH_MAP_OP
            | esc_id::KMD_CUDA_GET_STATIC_TOPOLOGY
            | esc_id::KMD_CUDA_REGISTER_RESOURCE
            | esc_id::KMD_CUDA_UNREGISTER_RESOURCE
            | esc_id::KMD_CUDA_ACQUIRE_CONTEXT
            | esc_id::KMD_CUDA_RELEASE_CONTEXT
            | esc_id::COMMON_QUERY_EVENT_STATE => {
                if payload.len() >= 4 {
                    payload[0..4].copy_from_slice(&1u32.to_le_bytes());
                }
                Ok(())
            }
            esc_id::KMD_CUDA_GET_API_VERSION => {
                if payload.len() < 4 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                payload[0..4].copy_from_slice(&12080u32.to_le_bytes()); // CUDA 12.8
                Ok(())
            }
            esc_id::KMD_CUDA_ALLOC_SYNC_OBJ => {
                if payload.len() < KmdCudaSyncObj::SIZE {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                let va = self.next_gpu_va;
                self.next_gpu_va = self.next_gpu_va.wrapping_add(0x1000);
                let sync = KmdCudaSyncObj {
                    sync_handle: 0x5100_0001,
                    flags: 1,
                    fence_gpu_va: va,
                    initial_value: 0,
                };
                sync.encode(&mut payload[..KmdCudaSyncObj::SIZE])
                    .map_err(|_| NvStatus::INVALID_ARGUMENT)
            }
            esc_id::KMD_CUDA_GET_P2P_CAPS => {
                if payload.len() < KmdCudaP2pCaps::SIZE {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                let mut req = KmdCudaP2pCaps::decode(&payload[..KmdCudaP2pCaps::SIZE])
                    .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
                req.p2p_caps_mask = controls::P2P_CAPS_UNLOCKED_MASK;
                req.encode(&mut payload[..KmdCudaP2pCaps::SIZE])
                    .map_err(|_| NvStatus::INVALID_ARGUMENT)
            }
            esc_id::KMD_NVML_GET_TELEMETRY => {
                if payload.len() < KmdNvmlTelemetry::SIZE {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                // T5 (docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md §6): the
                // local dispatcher has no live sensor source for any of
                // these fields (the one real path is the KMD's live GSP
                // temperature read). Refuse without writing the payload
                // instead of reporting fabricated constants as NVML data.
                Err(NvStatus::NOT_SUPPORTED)
            }
            esc_id::KMD_NVML_GET_UTILIZATION => {
                if payload.len() < KmdNvmlUtilization::SIZE {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                // T5 (spec §6): utilization requires real
                // submission/completion accounting (T6); no fabricated
                // idle percentage. Refuse without writing the payload.
                Err(NvStatus::NOT_SUPPORTED)
            }
            esc_id::COMMON_GET_PROCESS_ADAPTER_INFO => {
                if payload.len() < CommonProcessAdapterInfo::SIZE {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                let info = CommonProcessAdapterInfo {
                    adapter_id: 1,
                    gpu_id: 0x0100,
                    chip_id,
                    wddm_version: 0x3300,
                    flags: controls::SYSTEM_FEATURES_UNLOCKED_MASK,
                    reserved: [0; 38],
                };
                info.encode(&mut payload[..CommonProcessAdapterInfo::SIZE])
                    .map_err(|_| NvStatus::INVALID_ARGUMENT)
            }
            esc_id::KMD_QUERY_REGISTRY => {
                // `nvoglv64.dll` (`0x240` B, min `0x140` B) queries optional driver registry
                // overrides; leave the output value zeroed so the UMD uses clean defaults.
                if payload.len() < 0x110 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                Ok(())
            }
            esc_id::KMD_GET_PCI_LOCATION => {
                // `nvcuda64.dll` (`0x180493640`, `0x54` B = `0x30` hdr + `0x24` payload) reads
                // `[+0x3c, +0x40, +0x44]` = payload `[+0x0c, +0x10, +0x14]` (domain, bus, device).
                if payload.len() < 0x18 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                payload.fill(0);
                let pci_bus = (self.gpu_id >> 8) & 0xff;
                payload[0x0c..0x10].copy_from_slice(&0u32.to_le_bytes()); // domain = 0
                payload[0x10..0x14].copy_from_slice(&pci_bus.to_le_bytes()); // bus = 6
                payload[0x14..0x18].copy_from_slice(&self.pci_device.to_le_bytes()); // device (real, default 0)
                Ok(())
            }
            esc_id::KMD_GET_DEVICE_CONTEXT_HANDLE => {
                // `nvoglv64.dll` (`0x180a6755f` / `0x180a6c06a`, `0x38` B = `0x30` hdr + `8` B)
                // reads the 64-bit KMD device/context handle from payload `+0x00..+0x08`.
                if payload.len() < 8 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                let cookie = 0x0000_0001_0000_0000u64 | u64::from(self.next_client_handle);
                self.next_client_handle = self.next_client_handle.wrapping_add(1).max(0xc100_0001);
                payload[0..8].copy_from_slice(&cookie.to_le_bytes());
                Ok(())
            }
            // 0x0100_000f: KMD_GET_NODE_LIST (0x31c B total, 0x2ec B payload, used by `nvcuvid.dll` +0x6a6f).
            // Layout: payload[i*24..] = { engine_type: u32, reserved: u32, flags: u32, ... }, payload[0x2e8..0x2ec] = node_count.
            0x0100_000f => {
                if payload.len() >= 0x2ec {
                    // 1=3D/GR0, 11=CE/Copy, 19..21=NVENC0..2, 26/31=NVDEC0..1, 22=OFA0
                    const NODE_TYPES: [u32; 8] = [1, 11, 19, 20, 21, 26, 31, 22];
                    payload[..0x2ec].fill(0);
                    for (i, &etype) in NODE_TYPES.iter().enumerate() {
                        let off = i * 24;
                        // panic-audit: guarded(payload len >= 0x2ec and i < 8)
                        payload[off..off + 4].copy_from_slice(&etype.to_le_bytes());
                        // panic-audit: guarded(payload len >= 0x2ec and i < 8)
                        payload[off + 8..off + 12].copy_from_slice(&1u32.to_le_bytes());
                    }
                    payload[0x2e8..0x2ec].copy_from_slice(&(NODE_TYPES.len() as u32).to_le_bytes());
                }
                Ok(())
            }
            // 0x0100_0128: KMD_NVENC_QUERY_UNLIMITED_SESSIONS (0x31 B, 1-byte bool at +0x30).
            // Always return 1 (unlocked: bypasses GeForce consumer concurrent NVENC session cap).
            0x0100_0128 => {
                if !payload.is_empty() {
                    payload[0] = 1;
                }
                Ok(())
            }
            // 0x0100_0119: KMD_NVENC_SESSION_RESERVE (0x38 B) / 0x0100_013f: KMD_NVENC_SESSION_RELEASE (0x44 B)
            // / 0x0100_0089: KMD_VIDEO_CTX_INIT (0x34 B).
            0x0100_0119 => {
                if payload.len() >= 4 {
                    payload[0..4].copy_from_slice(&1u32.to_le_bytes());
                }
                Ok(())
            }
            0x0100_013f | 0x0100_0089 => Ok(()),
            // 0x0100_0021: KMD_QUERY_RESET_COUNT (0x38 B, 8-byte payload {is_lost=0, reset_count=0}).
            0x0100_0021 | 0x0100_007c | 0x0100_0088 => {
                payload.fill(0);
                Ok(())
            }
            esc_id::KMD_QUERY_CAPS_69
            | esc_id::KMD_QUERY_GL_CAPS_A7
            | esc_id::KMD_QUERY_GL_CAPS_124 => {
                if payload.len() < 0x10 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                Ok(())
            }
            esc_id::KMD_QUERY_GL_FEATURE => {
                if payload.len() < 0x78 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                Ok(())
            }
            esc_id::KMD_CUDA_QUERY_UVA_RANGE => {
                // `nvcuda64.dll` (`0x1804c5b75` / `0x1804df83e`, `0x45` B = `0x30` hdr + 21 B):
                // payload[0] = valid (1), payload[5..13] = va_start, payload[13..21] = va_end.
                if payload.len() < 0x15 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                payload.fill(0);
                payload[0] = 1;
                payload[5..13].copy_from_slice(&0x0000_0100_0000_0000u64.to_le_bytes());
                payload[13..21].copy_from_slice(&0x0000_7000_0000_0000u64.to_le_bytes());
                Ok(())
            }
            esc_id::KMD_CUDA_QUERY_VA_162 => {
                // `nvcuda64.dll` (`0x1804c70a3`, `0x50` B = `0x30` hdr + `0x20` B):
                // writes 64-bit GPU VA/handle to payload[0x18..0x20].
                if payload.len() < 0x20 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                let va = self.next_gpu_va;
                self.next_gpu_va = self.next_gpu_va.wrapping_add(0x0020_0000);
                payload[0x18..0x20].copy_from_slice(&va.to_le_bytes());
                Ok(())
            }
            esc_id::KMD_CUDA_QUERY_CTX_ID => {
                if payload.len() < 4 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                payload[0..4].copy_from_slice(&1u32.to_le_bytes());
                Ok(())
            }
            esc_id::KMD_D3D_SET_CTX_PROP
            | esc_id::KMD_D3D_QUERY_152
            | esc_id::KMD_D3D_QUERY_06B => {
                if payload.len() < 0x0c {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                Ok(())
            }
            esc_id::KMD_CUDA_SET_CTX_PARAM => {
                if payload.len() < 4 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                Ok(())
            }
            esc_id::COMMON_QUERY_CONTEXT_CHANNEL => {
                // `nvdxgdmal64.dll` (`0x7d` B, `0x18000acdf`): returns channel/context ID at `+0x34`
                // (`payload[0x04..0x08]`) and 64-bit notifier/handle token at `+0x50` (`payload[0x20..0x28]`).
                if payload.len() < 0x28 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                payload[0x04..0x08].copy_from_slice(&1u32.to_le_bytes());
                payload[0x20..0x28].copy_from_slice(&0u64.to_le_bytes());
                // Command/DMA buffer size in bytes at +0x6c (payload[0x3c..0x40]), checked >= 0x100 by nvwgf2umx.
                if payload.len() >= 0x40 {
                    payload[0x3c..0x40].copy_from_slice(&0x10000u32.to_le_bytes());
                }
                if payload.len() >= 0x44 {
                    payload[0x40..0x44].copy_from_slice(&0x4000u32.to_le_bytes());
                }
                Ok(())
            }
            esc_id::COMMON_DRS_QUERY => {
                // `nvoglv64.dll` (`0xac` B, `"NVDX"`): optional DRS/profile setting query.
                if payload.len() < 0x7c {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                Ok(())
            }
            _ => Err(NvStatus::NOT_SUPPORTED),
        }
    }

    /// Dispatches an REA-verified 48-byte `NvlEscapeHeader` packet in-place.
    pub fn dispatch_nvl_escape(
        &mut self,
        identity: Option<ProbedIdentity>,
        buf: &mut [u8],
    ) -> Result<usize, NvStatus> {
        if buf.len() < NVL_ESC_HEADER_BYTES {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        let hdr = NvlEscapeHeader::decode(&buf[..NVL_ESC_HEADER_BYTES])
            .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
        if !hdr.is_valid_signature() {
            return Err(NvStatus::INVALID_ARGUMENT);
        }
        let total_size = hdr.size as usize;
        if total_size < NVL_ESC_HEADER_BYTES || total_size > buf.len() {
            return Err(NvStatus::INVALID_ARGUMENT);
        }

        let payload = &mut buf[NVL_ESC_HEADER_BYTES..total_size]; // panic-audit: guarded(total_size at most buffer length check above)
        match hdr.escape_id {
            esc_id::KMD_ADAPTER_INFO => self.handle_kmd_adapter_info(identity, payload)?,
            esc_id::KMD_GET_REGISTRY_DWORD => {
                if payload.len() < 12 {
                    return Err(NvStatus::INVALID_ARGUMENT);
                }
                if hdr.client_signature == 0x4E56_4458 || hdr.client_signature == 0x4E56_474C {
                    // `nvwgf2umx` ("NVDX") uses `0x0100_0077` to map USERMODE PTIMER MMIO
                    // at `buf+0x34..0x3c` (`payload[4..12]`); returning NULL triggers its clean
                    // fallback in `ExecuteCommandLists`.
                    payload[4..12].fill(0);
                } else {
                    // `nvcuda64` ("NV**") expects non-zero status/value at `payload[4..8]`.
                    payload[4..8].copy_from_slice(&1u32.to_le_bytes());
                    payload[8..12].copy_from_slice(&NvStatus::OK.0.to_le_bytes());
                }
            }
            0x0100_000f => {
                if payload.len() >= 0x2ec {
                    const NODE_TYPES: [u32; 8] = [1, 11, 19, 20, 21, 26, 31, 22];
                    payload[..0x2ec].fill(0);
                    for (i, &etype) in NODE_TYPES.iter().enumerate() {
                        let off = i * 24;
                        // panic-audit: guarded(payload len >= 0x2ec and i < 8)
                        payload[off..off + 4].copy_from_slice(&etype.to_le_bytes());
                        // panic-audit: guarded(payload len >= 0x2ec and i < 8)
                        payload[off + 8..off + 12].copy_from_slice(&1u32.to_le_bytes());
                    }
                    payload[0x2e8..0x2ec].copy_from_slice(&(NODE_TYPES.len() as u32).to_le_bytes());
                }
            }
            0x0100_0128 => {
                if !payload.is_empty() {
                    payload[0] = 1;
                }
            }
            0x0100_0119 => {
                if payload.len() >= 4 {
                    payload[0..4].copy_from_slice(&1u32.to_le_bytes());
                }
            }
            0x0100_013f | 0x0100_0089 => {}
            0x0100_0021 | 0x0100_007c | 0x0100_0088 => {
                payload.fill(0);
            }
            esc_id::KMD_QUERY_REGISTRY
            | esc_id::KMD_GET_DRIVER_VERSION
            | esc_id::KMD_GET_PCI_LOCATION
            | esc_id::KMD_QUERY_FEATURE_MASK
            | esc_id::KMD_GET_DEVICE_CONTEXT_HANDLE
            | esc_id::KMD_QUERY_CAPS_69
            | esc_id::KMD_QUERY_GL_CAPS_A7
            | esc_id::KMD_QUERY_GL_CAPS_124
            | esc_id::KMD_QUERY_GL_FEATURE
            | esc_id::KMD_QUERY_REBAR_STATE
            | esc_id::KMD_D3D_SET_CTX_PROP
            | esc_id::KMD_D3D_QUERY_152
            | esc_id::KMD_D3D_QUERY_06B
            | esc_id::KMD_QUERY_NVENC_CAPS
            | esc_id::KMD_CUDA_QUERY_UVA_RANGE
            | esc_id::KMD_QUERY_WDDM_CAPS
            | esc_id::KMD_QUERY_TCC_MODE
            | esc_id::KMD_CUDA_INIT_ADAPTER
            | esc_id::KMD_CUDA_QUERY_GPU_VA_CAPS
            | esc_id::KMD_CUDA_ALLOC_SYNC_OBJ
            | esc_id::KMD_CUDA_FREE_SYNC_OBJ
            | esc_id::KMD_CUDA_SET_CONTEXT_ATTR
            | esc_id::KMD_CUDA_QUERY_ENGINE_CAPS
            | esc_id::KMD_CUDA_RESERVE_VA
            | esc_id::KMD_CUDA_BATCH_MAP_OP
            | esc_id::KMD_CUDA_GET_API_VERSION
            | esc_id::KMD_CUDA_QUERY_VA_162
            | esc_id::KMD_CUDA_GET_STATIC_TOPOLOGY
            | esc_id::KMD_CUDA_REGISTER_RESOURCE
            | esc_id::KMD_CUDA_UNREGISTER_RESOURCE
            | esc_id::KMD_CUDA_GET_P2P_CAPS
            | esc_id::KMD_CUDA_ACQUIRE_CONTEXT
            | esc_id::KMD_CUDA_RELEASE_CONTEXT
            | esc_id::KMD_CUDA_QUERY_CTX_ID
            | esc_id::KMD_CUDA_SET_CTX_PARAM
            | esc_id::KMD_NVML_QUERY_POWER_STATE
            | esc_id::KMD_NVML_GET_TELEMETRY
            | esc_id::KMD_NVML_GET_UTILIZATION
            | esc_id::COMMON_QUERY_CONTEXT_CHANNEL
            | esc_id::COMMON_DRS_QUERY
            | esc_id::COMMON_QUERY_EVENT_STATE
            | esc_id::COMMON_GET_PROCESS_ADAPTER_INFO => {
                self.handle_kmd_or_common_escape(hdr.escape_id, identity, payload)?
            }
            esc_id::RM_ALLOC_NVOS21 => {
                // `nvcuda64.dll` sends 32B `RmAlloc21` (NVOS21), while `621.01` `nvml.dll`
                // sends 48B `RmAlloc` (NVOS64 layout) under the same `0x05000003` opcode.
                if payload.len() == RmAlloc::SIZE {
                    let mut req =
                        RmAlloc::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
                    match self.alloc_object(req.h_root, req.h_parent, req.h_new, req.class) {
                        Ok(h) => {
                            if req.h_root == 0 {
                                req.h_root = h;
                                req.h_new = h;
                            }
                            req.status = NvStatus::OK.0;
                        }
                        Err(st) => req.status = st.0,
                    }
                    req.encode(payload)
                        .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
                } else {
                    let mut req =
                        RmAlloc21::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
                    match self.alloc_object(req.h_root, req.h_parent, req.h_new, req.class) {
                        Ok(h) => {
                            if req.h_root == 0 {
                                req.h_root = h;
                                req.h_new = h;
                            }
                            req.status = NvStatus::OK.0;
                        }
                        Err(st) => req.status = st.0,
                    }
                    req.encode(payload)
                        .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
                }
            }
            esc_id::RM_CONFIG_GET => self.handle_config_get(identity, payload)?,
            esc_id::RM_FREE => {
                let mut req = RmFree::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
                req.status = self.free_object(req.h_root, req.h_object).0;
                req.encode(payload)
                    .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
            }
            esc_id::RM_VID_HEAP_CONTROL => self.handle_vid_heap_control(payload)?,
            esc_id::RM_I2C_ACCESS => self.handle_i2c_access(payload)?,
            esc_id::RM_MAP_MEMORY => self.handle_map_memory(payload)?,
            esc_id::RM_MAP_MEMORY_DMA => self.handle_map_memory_dma(payload)?,
            esc_id::RM_UNMAP_MEMORY_DMA => self.handle_unmap_memory_dma(payload)?,
            esc_id::RM_ALLOC_CONTEXT_DMA2 => self.handle_alloc_context_dma2(payload)?,
            esc_id::RM_BIND_CONTEXT_DMA => self.handle_bind_context_dma(payload)?,
            esc_id::RM_ALLOC_MEMORY64 => self.handle_alloc_memory64(payload)?,
            esc_id::RM_ALLOC_WITH_RIGHTS => {
                let mut req = RmAlloc::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
                match self.alloc_object(req.h_root, req.h_parent, req.h_new, req.class) {
                    Ok(h) => {
                        if req.h_root == 0 {
                            req.h_root = h;
                            req.h_new = h;
                        }
                        req.status = NvStatus::OK.0;
                    }
                    Err(st) => req.status = st.0,
                }
                req.encode(payload)
                    .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
            }
            esc_id::RM_CONTROL => {
                let mut req = RmControl::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
                req.status = self.handle_control(&req).0;
                req.encode(payload)
                    .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
            }
            esc_id::RM_DUP_OBJECT => {
                let mut req =
                    RmDupObject::decode(payload).map_err(|_| NvStatus::INVALID_ARGUMENT)?;
                req.status = self.dup_object(&req).0;
                req.encode(payload)
                    .map_err(|_| NvStatus::INVALID_ARGUMENT)?;
            }
            esc_id::RM_ALLOC_INLINE => self.handle_alloc_inline(payload)?,
            esc_id::RM_CONTROL_INLINE => self.handle_control_inline(identity, payload)?,
            esc_id::RM_SHARE => self.handle_share(payload)?,
            _ => {
                return match hdr.category() {
                    EscapeCategory::Kmd | EscapeCategory::Common | EscapeCategory::Rm => {
                        Err(NvStatus::NOT_SUPPORTED)
                    }
                    EscapeCategory::Unknown(_) => Err(NvStatus::INVALID_ARGUMENT),
                };
            }
        }
        // Mark `NvlEscapeHeader+0x2c` = 1 (`NVL_ESC_STATUS_SUCCESS`) checked by `nvcuda64.dll`.
        buf[0x2c..0x30].copy_from_slice(&NVL_ESC_STATUS_SUCCESS.to_le_bytes());
        Ok(total_size)
    }
}
