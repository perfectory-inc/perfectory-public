"""The Silver refresh's lane wiring (root ADR-0169).

What a run decides (the ledger's newest complete release, the table's own record of it) is the
publisher's and is tested there (`remote_lakehouse_job/silver_refresh/tests.rs`). This holds the
pieces around it together: every lane contract is the table of an AWS lane started by its inputs, and a
pipeline-graph edge that lane's command carries out. The host's unit template and its script left with the
host (W136, 2026-12-15).
"""

import json
import pathlib
import sys
import unittest

ORCHESTRATION = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ORCHESTRATION / "dags"))

import job_specs  # noqa: E402

PLATFORM = job_specs.PLATFORM_ROOT
CONTRACTS = PLATFORM / "infra/lakehouse/contracts"
GRAPH = PLATFORM / "docs/catalog/pipeline-graph.v1.json"
AWS = PLATFORM / "config/aws-platform.contract.json"
COMMAND = "run-silver-refresh"


def all_jobs():
    listed = json.loads(job_specs.JOBS.read_text(encoding="utf-8"))
    return [*listed["jobs"], *listed.get("aws_jobs", [])]


def source_writers():
    """Each table a job writes from a source (an edge from a node with no table) -> that job: a lane's job."""
    graph = json.loads(GRAPH.read_text(encoding="utf-8"))
    tables = {node["id"]: node.get("table_name") for node in graph["nodes"]}
    edges = {edge["id"]: edge for edge in graph["edges"]}
    return {tables[edges[edge]["to"]]: job for job in all_jobs()
            for edge in job["pipeline_graph_edges"] if edge in edges and not tables.get(edges[edge]["from"])}


def lane_contracts():
    """Every lane's contract: a hand lane's file, then each HUB family entry's `silver_refresh` block as
    lakehouse-domain `hub_lane_family` derives it (root ADR-0551), named `hub-family-<lane>`."""
    for path in sorted(CONTRACTS.glob("*.json")):
        document = json.loads(path.read_text(encoding="utf-8"))
        if isinstance(document, dict) and "silver_refresh" in document:
            yield path.name, document
    for path in sorted(CONTRACTS.glob("hub-lane-family-*.v1.json")):
        family = json.loads(path.read_text(encoding="utf-8"))
        for lane in sorted(family["lanes"]):
            snake = lane.replace("-", "_")
            yield f"hub-family-{lane}", {"silver_refresh": {
                "table": f"silver.{snake}", "roles": {"source": f"hubgokr__{snake}"},
                "export": f"export-{lane}-silver-handoff"}}


class TheLanes(unittest.TestCase):
    def test_every_lane_contract_is_an_aws_lane_started_by_its_inputs(self):
        # One lane per contract (root ADR-0171): the writer of the contract's table from its source is the job of
        # an AWS lane of the same id with no host copy, which its inputs start.
        lanes = json.loads(AWS.read_text(encoding="utf-8"))["collect"]["lanes"]
        writers = source_writers()
        for _, document in lane_contracts():
            table = document["silver_refresh"]["table"]
            with self.subTest(table=table):
                job = writers[table]
                self.assertEqual(lanes[job["id"]]["handover"], "none")
                # What starts it is its job's started_by (its definition, SSOT item 5); the lane states none.
                self.assertEqual(job["started_by"], "inputs")

    def test_every_lane_contract_is_a_graph_edge_the_refresh_carries_out(self):
        graph = json.loads(GRAPH.read_text(encoding="utf-8"))
        tables = {node["id"]: node.get("table_name") for node in graph["nodes"]}
        found = list(lane_contracts())
        # The hub lanes of root ADR-0169 step 2 (건축인허가 root ADR-0356, 총괄표제부 root ADR-0357) and
        # the nine VWorld land lanes of step 3 (토지소유 root ADR-0360, 용도지역지구 root ADR-0362).
        # The HUB family lanes (root ADR-0551) are entries, not files: they are not counted here.
        hand = [name for name, _ in found if not name.startswith("hub-family-")]
        self.assertEqual(sorted(name.split("-")[0] for name in hand), ["hub"] * 22 + ["vworld"] * 11)
        for name, document in found:
            with self.subTest(contract=name):
                lane = document["silver_refresh"]
                # A hub lane reads roles of one ledger month; a land lane one source by its members.
                origin, slugs = (("source-building-hub-bulk", set(lane["roles"].values())) if "roles" in lane
                                 else ("source-vworld-dataset", {lane["source"]}))
                edges = [edge for edge in graph["edges"] if tables.get(edge["to"]) == lane["table"]
                         and edge["from"] == origin]
                self.assertEqual(len(edges), 1, f"{lane['table']} has one source edge")
                via = edges[0]["via"]
                self.assertIn(lane["export"], via)
                self.assertIn(COMMAND, via)
                self.assertNotIn("platforms/foundation-platform/scripts/load/land-use-batch-load.sh", via)
                self.assertLessEqual(set(edges[0].get("source_slugs", [])), slugs)
                self.assertTrue(edges[0].get("source_slugs"), "the edge names the slugs it reads")

    def test_no_lane_contract_names_its_release(self):
        for name, document in lane_contracts():
            with self.subTest(contract=name):
                self.assertFalse({"selected_vintage", "objects", "granularity_counts"} & set(document))
                self.assertFalse({"selected_vintage", "objects"} & set(document["silver_refresh"]))


if __name__ == "__main__":
    unittest.main()
