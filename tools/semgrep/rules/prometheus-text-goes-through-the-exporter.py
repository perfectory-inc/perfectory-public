# Fixture for tools/semgrep/rules/prometheus-text-goes-through-the-exporter.yml (`opengrep scan --test`). Not run.


def lines(name, value):
    return [
        # ruleid: prometheus-text-goes-through-the-exporter
        f"# HELP {name} The value.",
        # ruleid: prometheus-text-goes-through-the-exporter
        f"# TYPE {name} gauge",
        f"{name} {value}",
    ]


# ok: prometheus-text-goes-through-the-exporter
# TYPE comments in code are not exposition.
