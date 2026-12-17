use super::*;

pub(super) fn info(backend: &mut dyn GpuControlBackend) -> Result<String, String> {
    let adapters = backend.enumerate_adapters().map_err(display_error)?;
    if adapters.is_empty() {
        return Ok("No NVIDIA adapters were returned by the selected backend.".to_owned());
    }
    let mut output = String::new();
    for adapter in adapters {
        write_adapter(&mut output, &adapter);
    }
    Ok(output)
}

pub(super) fn write_adapter(output: &mut String, adapter: &AdapterInfo) {
    output.push_str(&format!(
        "Adapter {:#06x}: {}\n",
        adapter.adapter_id, adapter.name
    ));
    output.push_str(&format!(
        "  Driver version: {}  Branch: {}\n",
        adapter.driver_version, adapter.branch
    ));
    output.push_str(&format!(
        "  VRAM: {} MiB total, {} MiB free\n",
        display_optional(adapter.vram_total_mb),
        display_optional(adapter.vram_free_mb),
    ));
    let pci = adapter.pci_location.map_or_else(
        || "unavailable".to_owned(),
        |value| {
            format!(
                "{:04x}:{:02x}:{:02x}",
                value.domain, value.bus, value.device
            )
        },
    );
    output.push_str(&format!(
        "  PCI: {pci}  REBAR raw state: {}  TCC raw state: {}  power state: {}\n",
        display_optional(adapter.rebar_state),
        adapter
            .tcc_mode_state
            .map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
        adapter
            .power_state
            .map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
    ));
    output.push_str(&format!(
        "  NVENC queried session limit: {}\n",
        display_optional(adapter.nvenc_sessions_max),
    ));
    output.push_str(&format!(
        "  Feature mask: {}  WDDM caps mask: {}  CUDA API: {}  P2P caps mask: {}\n",
        display_optional(adapter.feature_mask),
        display_optional(adapter.wddm_caps_mask),
        display_optional(adapter.cuda_api_version),
        display_optional(adapter.p2p_caps_mask)
    ));
    output.push_str("  ");
    output.push_str(&crate::backend::format_cuda_uva_range(
        adapter.cuda_uva_range,
    ));
    output.push('\n');
}
