"""How a pipeline-graph node is named as a dataset (root ADR-0117 §3, ADR-0609 §4).

One rule for every name of a node: Airflow's assets, Dagster's asset keys and the asset reconciler
name it through this module, so a run and the plan land on the same dataset.

- A lakehouse table (silver./gold./reference.) is on the `iceberg` platform, the entity the
  lakehouse ingestion fills with columns and snapshots.
- Every other node (sources, serving tables, surfaces) is on the `perfectory` platform.
"""

DECLARED = "perfectory"
LAKEHOUSE = "iceberg"
LAKEHOUSE_NAMESPACES = ("silver.", "gold.", "reference.")


def name_of(node):
    return node.get("table_name") or node["id"]


def platform_of(node):
    return LAKEHOUSE if name_of(node).startswith(LAKEHOUSE_NAMESPACES) else DECLARED
