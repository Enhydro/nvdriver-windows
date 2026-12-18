use super::*;
use crate::backend::{GpuControlBackend, MockBackend};

#[test]
fn unavailable_cuda_uva_range_is_null() {
    let mut values = MockBackend::default().enumerate_adapters().unwrap();
    values[0].cuda_uva_range = None;
    assert!(adapters(&values).contains("\"cuda_uva_range\":null"));
}

#[test]
fn quotes_json_control_characters() {
    assert_eq!(quote("a\"\\\n\t"), "\"a\\\"\\\\\\n\\t\"");
    assert!(command_result("info", "{}").starts_with("{\"command\":\"info\""));
}
