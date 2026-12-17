use super::*;

#[test]
fn source_labels_round_trip() {
    for (source, label) in [
        (Source::BackendQuery, "backend_query"),
        (Source::Mock, "mock"),
        (Source::SyntheticOfflineModel, "synthetic_offline_model"),
        (Source::Unavailable, "unavailable"),
    ] {
        assert_eq!(source.label(), label);
        assert_eq!(Source::parse(label), Ok(source));
    }
}

#[test]
fn unknown_source_label_is_rejected() {
    assert_eq!(
        Source::parse("synthetic"),
        Err("unknown source label \"synthetic\"".to_owned())
    );
}
