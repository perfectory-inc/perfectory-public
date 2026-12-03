// Fixture for tools/semgrep/rules/prometheus-text-goes-through-the-exporter.yml (`opengrep scan --test`). Not compiled.

// The onbid rate series before W126: HELP and TYPE by hand, the label not escaped.
fn rate_series(rates: &[RateEvidence]) -> String {
    let mut text = String::new();
    for rate in rates {
        // ruleid: prometheus-text-goes-through-the-exporter
        text.push_str(&format!("# HELP {name} {help}\n# TYPE {name} gauge\n"));
        text.push_str(&format!("{name}{{api=\"{}\"}} {}\n", rate.api, rate.requests));
    }
    text
}

// The API's gauges before W126.
const HELP: &str = concat!(
    // ruleid: prometheus-text-goes-through-the-exporter
    "# HELP foundation_main_red_jobs How many jobs are red on main.\n",
    // ruleid: prometheus-text-goes-through-the-exporter
    "# TYPE foundation_main_red_jobs gauge\n",
);

// The accepted form.
fn main_red(red_jobs: u32) -> String {
    let recorder = metrics_exporter_prometheus::PrometheusBuilder::new().build_recorder();
    metrics::with_local_recorder(&recorder, || {
        // ok: prometheus-text-goes-through-the-exporter
        metrics::describe_gauge!("foundation_main_red_jobs", "How many jobs are red on main.");
        metrics::gauge!("foundation_main_red_jobs").set(f64::from(red_jobs));
    });
    recorder.handle().render()
}
