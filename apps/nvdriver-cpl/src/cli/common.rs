use super::*;

pub(super) fn resolve_adapter(
    backend: &mut dyn GpuControlBackend,
    adapter_arg: Option<&String>,
) -> Result<u32, String> {
    Ok(resolve_adapter_info(backend, adapter_arg)?.adapter_id)
}

pub(super) fn resolve_adapter_info(
    backend: &mut dyn GpuControlBackend,
    adapter_arg: Option<&String>,
) -> Result<AdapterInfo, String> {
    let id = adapter_arg
        .map(|value| parse_adapter_id(value))
        .transpose()?;
    let mut adapters = backend
        .enumerate_adapters()
        .map_err(display_error)?
        .into_iter();
    match id {
        Some(id) => adapters
            .find(|adapter| adapter.adapter_id == id)
            .ok_or_else(|| format!("unknown adapter id {id:#x}")),
        None => adapters
            .next()
            .ok_or_else(|| "no adapter available".to_owned()),
    }
}

pub(super) fn parse_adapter_id(value: &str) -> Result<u32, String> {
    let parsed = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .map_or_else(
            || value.parse::<u32>(),
            |digits| u32::from_str_radix(digits, 16),
        );
    parsed.map_err(|_| format!("invalid adapter id {value:?}; use decimal or 0x-prefixed hex"))
}

pub(super) fn parse_u32(value: &str) -> Result<u32, String> {
    value
        .parse::<u32>()
        .map_err(|_| format!("invalid unsigned integer {value:?}"))
}

pub(super) fn display_optional(value: Option<u32>) -> String {
    value.map_or_else(|| "unavailable".to_owned(), |value| value.to_string())
}

pub(super) fn display_error(error: BackendError) -> String {
    error.to_string()
}
