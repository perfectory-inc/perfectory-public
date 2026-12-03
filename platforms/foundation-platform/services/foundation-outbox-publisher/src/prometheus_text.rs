//! Prometheus text for node-exporter textfiles, written by `metrics-exporter-prometheus` (root
//! ADR-0410 R1, W126): it writes `# HELP` and `# TYPE` and escapes label values, as the API's
//! `/metrics` does.

/// The Prometheus text of the metrics `record` sets, through a recorder of their own. A family with no
/// series writes nothing.
pub fn render(record: impl FnOnce()) -> String {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    metrics::with_local_recorder(&recorder, record);
    recorder.handle().render()
}
