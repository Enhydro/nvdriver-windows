use super::layout::{
    CTRL_CHAN_STOP_CHANNEL, CTRL_GPU_EVICT_CTX, ENGINE_GR0, GR0_SIBLING_COUNT, GR_GLOBAL_COUNT,
    KMD_GR_VA_BASE, MAX_HW_CHANNELS, MAX_HW_VASPACES,
};
use super::mmu::{now_us, sleep_100us, zero_slice};
use super::types::HwExecManager;
use crate::gsp_session::GspRuntimeSession;
use crate::pci::MappedBar0;
use core::sync::atomic::Ordering;

impl HwExecManager {
    /// Destroys a single channel (frees GSP objects and DMA) when a WDDM context is destroyed.
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub unsafe fn destroy_channel(
        &mut self,
        mut gsp: Option<&mut GspRuntimeSession>,
        bar0: &mut MappedBar0,
        context_handle: u32,
    ) {
        for i in 0..MAX_HW_CHANNELS {
            if self.channels[i].in_use && self.channels[i].context_handle == context_handle {
                // Disarm poller thread cleanly before freeing sem_dma / GSP channel state.
                self.channels[i].sem_cpu_va.store(0, Ordering::Release);
                self.channels[i]
                    .pending_sib_mask
                    .store(0, Ordering::Release);
                for sib in &mut self.channels[i].siblings {
                    sib.sem_cpu_va.store(0, Ordering::Release);
                }
                let ep = self.poller_epoch.load(Ordering::Acquire);
                let wait_dl = now_us().saturating_add(20_000);
                while self.poller_epoch.load(Ordering::Acquire).wrapping_sub(ep) < 2
                    && now_us() < wait_dl
                {
                    sleep_100us();
                }
                if let Some(g) = gsp.as_deref_mut() {
                    if g.ready {
                        g.drain_events_to_klog(bar0);
                        let client = g.static_info.internal_client;
                        let device = g.static_info.internal_device;
                        let subdev = g.static_info.internal_subdevice;
                        // 1. Preempt/idle/unbind sibling channels + primary channel cleanly!
                        for s in 0..GR0_SIBLING_COUNT {
                            let sh = self.channels[i].siblings[s].chan_handle;
                            if sh != 0 {
                                self.rpc_buf[0] = 0;
                                let _ = g.forward_rm_control_obj_live(
                                    bar0,
                                    client,
                                    sh,
                                    CTRL_CHAN_STOP_CHANNEL,
                                    &mut self.rpc_buf[..1],
                                );
                            }
                        }
                        if self.channels[i].chan_handle != 0 {
                            self.rpc_buf[0] = 0; // bImmediate = 0
                            let _ = g.forward_rm_control_obj_live(
                                bar0,
                                client,
                                self.channels[i].chan_handle,
                                CTRL_CHAN_STOP_CHANNEL,
                                &mut self.rpc_buf[..1],
                            );
                        }
                        // 2. Evict GR0 context buffers from FECS before freeing main_ctx_dma!
                        if (self.channels[i].node_ordinal == 0
                            || self.channels[i].node_ordinal == 3)
                            && self.channels[i].chan_handle != 0
                        {
                            zero_slice(&mut self.rpc_buf[..0x14]);
                            self.rpc_buf[0x00..0x04].copy_from_slice(&ENGINE_GR0.to_le_bytes());
                            self.rpc_buf[0x04..0x08].copy_from_slice(&client.to_le_bytes());
                            self.rpc_buf[0x0c..0x10].copy_from_slice(&client.to_le_bytes());
                            self.rpc_buf[0x10..0x14]
                                .copy_from_slice(&self.channels[i].chan_handle.to_le_bytes());
                            let _ = g.forward_rm_control_obj_live(
                                bar0,
                                client,
                                subdev,
                                CTRL_GPU_EVICT_CTX,
                                &mut self.rpc_buf[..0x14],
                            );
                        }
                        if self.channels[i].compute_handle != 0 {
                            let _ = g.forward_rm_free_live(
                                bar0,
                                client,
                                self.channels[i].chan_handle,
                                self.channels[i].compute_handle,
                            );
                        }
                        if self.channels[i].gr3d_handle != 0 {
                            let _ = g.forward_rm_free_live(
                                bar0,
                                client,
                                self.channels[i].chan_handle,
                                self.channels[i].gr3d_handle,
                            );
                        }
                        if self.channels[i].i2m_handle != 0 {
                            let _ = g.forward_rm_free_live(
                                bar0,
                                client,
                                self.channels[i].chan_handle,
                                self.channels[i].i2m_handle,
                            );
                        }
                        if self.channels[i].twod_handle != 0 {
                            let _ = g.forward_rm_free_live(
                                bar0,
                                client,
                                self.channels[i].chan_handle,
                                self.channels[i].twod_handle,
                            );
                        }
                        if self.channels[i].copy_handle != 0 {
                            let _ = g.forward_rm_free_live(
                                bar0,
                                client,
                                self.channels[i].chan_handle,
                                self.channels[i].copy_handle,
                            );
                        }
                        if self.channels[i].chan_handle != 0 {
                            let _ = g.forward_rm_free_live(
                                bar0,
                                client,
                                self.channels[i].tsg_handle,
                                self.channels[i].chan_handle,
                            );
                        }
                        for s in 0..GR0_SIBLING_COUNT {
                            let sh = self.channels[i].siblings[s].chan_handle;
                            if sh != 0 {
                                let c = self.channels[i].siblings[s].compute_handle;
                                let g3 = self.channels[i].siblings[s].gr3d_handle;
                                let g2 = self.channels[i].siblings[s].twod_handle;
                                if c != 0 {
                                    let _ = g.forward_rm_free_live(bar0, client, sh, c);
                                }
                                if g3 != 0 {
                                    let _ = g.forward_rm_free_live(bar0, client, sh, g3);
                                }
                                if g2 != 0 {
                                    let _ = g.forward_rm_free_live(bar0, client, sh, g2);
                                }
                                let _ = g.forward_rm_free_live(
                                    bar0,
                                    client,
                                    self.channels[i].tsg_handle,
                                    sh,
                                );
                            }
                        }
                        if self.channels[i].tsg_handle != 0 {
                            let _ = g.forward_rm_free_live(
                                bar0,
                                client,
                                device,
                                self.channels[i].tsg_handle,
                            );
                        }
                    }
                }
                self.channels[i].instance_dma.take();
                self.channels[i].userd_dma.take();
                self.channels[i].mthdbuf_dma.take();
                self.channels[i].err_notif_dma.take();
                self.channels[i].gpfifo_dma.take();
                self.channels[i].fence_pb_dma.take();
                self.channels[i].sem_dma.take();
                self.channels[i].main_ctx_dma.take();
                self.channels[i].patch_ctx_dma.take();
                self.channels[i].num_siblings = 0;
                for sib in &mut self.channels[i].siblings {
                    sib.ready = false;
                    sib.chan_handle = 0;
                    sib.compute_handle = 0;
                    sib.gr3d_handle = 0;
                    sib.twod_handle = 0;
                    sib.instance_dma.take();
                    sib.userd_dma.take();
                    sib.mthdbuf_dma.take();
                    sib.gpfifo_dma.take();
                    sib.fence_pb_dma.take();
                    sib.sem_dma.take();
                }
                let va_idx = self.channels[i].vaspace_idx;
                self.channels[i].in_use = false;
                self.channels[i].ready = false;
                self.channels[i].context_handle = 0;
                if va_idx < MAX_HW_VASPACES && self.vaspaces[va_idx].in_use {
                    let mut still_used = false;
                    for c in 0..MAX_HW_CHANNELS {
                        if self.channels[c].in_use && self.channels[c].vaspace_idx == va_idx {
                            still_used = true;
                            break;
                        }
                    }
                    if !still_used {
                        if let Some(g) = gsp.as_deref_mut() {
                            if g.ready && self.vaspaces[va_idx].gsp_vaspace_handle != 0 {
                                let _ = g.forward_rm_free_live(
                                    bar0,
                                    g.static_info.internal_client,
                                    g.static_info.internal_device,
                                    self.vaspaces[va_idx].gsp_vaspace_handle,
                                );
                            }
                        }
                        self.vaspaces[va_idx].gsp_vaspace_handle = 0;
                        self.vaspaces[va_idx].pd4_dma.take();
                        self.vaspaces[va_idx].pd3_dma.take();
                        self.vaspaces[va_idx].kmd_pd1_dma.take();
                        self.vaspaces[va_idx].kmd_pd0_dma.take();
                        self.vaspaces[va_idx].kmd_pt_dma.take();
                        for pt in &mut self.vaspaces[va_idx].kmd_gr_pts {
                            pt.take();
                        }
                        self.vaspaces[va_idx].global_gr_vas = [0; GR_GLOBAL_COUNT];
                        self.vaspaces[va_idx].next_gr_va = KMD_GR_VA_BASE;
                        self.vaspaces[va_idx].root_pd2_pa = 0;
                        self.vaspaces[va_idx].in_use = false;
                    }
                }
                break;
            }
        }
    }
}
