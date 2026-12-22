"""What the Lakekeeper catalog holds is generated from the pipeline graph.

scripts/catalog/declared_definitions.py lakekeeper_declaration: the tables a definition marks `catalog: lakekeeper`,
each AWS lane's grants on them (select on a table its edges read, write on a table its load feeds) and the Bronze
sources whose ledger rows move with those lanes. What failing this prevents: a switched table that no lane loads would
stand empty. Every job is an AWS lane's (SSOT 19), so the host list is refused.
"""

from __future__ import annotations

import copy
import importlib.util
import json
import pathlib
import sys
import tempfile
import unittest

REPOSITORY = pathlib.Path(__file__).resolve().parents[4]


def load(name: str, relative: str):
    spec = importlib.util.spec_from_file_location(name, REPOSITORY / relative)
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


declared = load("declared_definitions_for_lakekeeper", "scripts/catalog/declared_definitions.py")


def documents(marked=True):
    nodes = [
        {"id": "source-x", "type": "source_group"},
        {"id": "silver-x-attempt", "type": "silver_table", "table_name": "silver.x_attempt"},
        {"id": "silver-x-file", "type": "silver_table", "table_name": "silver.x_file"},
    ]
    if marked:
        for node in nodes[1:]:
            node["catalog"] = "lakekeeper"
    edges = [
        {"id": "source-x-to-silver-x-attempt", "from": "source-x", "to": "silver-x-attempt", "relation": "feeds"},
        {"id": "source-x-to-silver-x-file", "from": "source-x", "to": "silver-x-file", "relation": "feeds"},
        {"id": "silver-x-attempt-to-source-x", "from": "silver-x-attempt", "to": "source-x", "relation": "schedules"},
    ]
    jobs = [
        {"id": "x_collect", "dagster_group": "collect", "description": "a collector", "started_by": "schedule",
         "pipeline_graph_edges": [edge["id"] for edge in edges]},
        {"id": "x_silver", "dagster_group": "silver", "description": "a load", "started_by": "inputs",
         "pipeline_graph_edges": [edges[0]["id"], edges[1]["id"]]},
    ]
    return {declared.GRAPH: {"nodes": nodes, "edges": edges}, declared.JOBS: {"aws_jobs": jobs},
            declared.R2: {}}


def with_bake(**fields):
    """documents() with a by-PNU lane `x-kind` whose bake serves silver.x_file (a Gold in production)."""
    docs = documents()
    docs[declared.R2] = {"by_pnu_lanes": {"x-kind": {"kind": "x", "section": "x"}}}
    docs[declared.GRAPH]["nodes"].append({"id": "x-kind-by-pnu-section-packs", "type": "serving_surface"})
    docs[declared.GRAPH]["edges"].append({"id": "silver-x-file-to-x-kind-by-pnu-section-packs", "from": "silver-x-file",
                                          "to": "x-kind-by-pnu-section-packs", "relation": "feeds"})
    job = {"id": "x_bake", "dagster_group": "gold", "description": "a bake", "started_by": "inputs",
           "commits": "as_it_goes", "pipeline_graph_edges": ["silver-x-file-to-x-kind-by-pnu-section-packs"]}
    job.update(fields)
    docs[declared.JOBS]["aws_jobs"].append(job)
    return docs


AWS = {"collect": {"lanes": {
    "x_collect": {"handover": "none", "write_prefixes": ["bronze/source=xorkr__x_detail/", "media/display/"]},
    "x_silver": {"handover": "none", "write_prefixes": []},
}}}


class TheDeclaration(unittest.TestCase):

    def test_a_by_pnu_bake_pins_what_it_serves_and_loads_nothing(self):
        # 2026-12-10 (W129): six bakes holding select alone were refused 403 on the tag that pins the Gold they
        # serve. The pin is its own grant, not `write`, which names the table's one load.
        aws = {"collect": {"lanes": {**AWS["collect"]["lanes"], "x_bake": {"write_prefixes": ["serving/x/"]}}}}
        made = declared.lakekeeper_declaration(with_bake(), aws)
        self.assertEqual(made["lanes"]["x_bake"], {"select": ["silver.x_file"], "pin": ["silver.x_file"]})
        self.assertEqual(made["lanes"]["x_silver"], {"write": ["silver.x_attempt", "silver.x_file"]})
        self.assertNotIn("pin", declared.lakekeeper_declaration(with_bake(commits="nothing"), aws)["lanes"]["x_bake"])
    def test_a_load_reads_the_code_tables_its_contract_step_reads_without_an_edge(self):
        # 2026-12-19: the complex lane's rows check said the code change table was "not read" (no edge, no grant).
        docs = documents()
        docs[declared.GRAPH]["nodes"] += [{"id": f"code-{n}", "type": "silver_table", "table_name": table,
                                           "catalog": "lakekeeper"} for n, table in enumerate(declared.CHECK_READS)]
        aws = {"collect": {"lanes": {**AWS["collect"]["lanes"], "code_silver": {"write_prefixes": []}}}}
        docs[declared.GRAPH]["edges"] += [{"id": f"source-x-to-code-{n}", "from": "source-x", "to": f"code-{n}",
                                           "relation": "feeds"} for n in range(len(declared.CHECK_READS))]
        docs[declared.JOBS]["aws_jobs"].append({"id": "code_silver", "dagster_group": "silver", "description": "codes",
                                                "started_by": "inputs", "pipeline_graph_edges": [
                                                    f"source-x-to-code-{n}" for n in range(len(declared.CHECK_READS))]})
        made = declared.lakekeeper_declaration(docs, aws)
        self.assertEqual(made["lanes"]["x_silver"]["select"], sorted(declared.CHECK_READS))
        self.assertEqual(made["lanes"]["x_collect"], {"select": ["silver.x_attempt"]})
        self.assertEqual(declared.job_tables(docs)["jobs"]["x_silver"],
                         sorted({*declared.CHECK_READS, "silver.x_attempt", "silver.x_file"}))
        self.assertEqual(declared.job_tables(docs)["jobs"]["x_collect"], ["silver.x_attempt", "silver.x_file"])
        # No edge: a new code release starts no load.
        self.assertFalse([e for e in docs[declared.GRAPH]["edges"] if e["to"] in ("silver-x-attempt", "silver-x-file")
                          and e["from"].startswith("code-")])

    def test_the_code_tables_are_the_ones_the_contract_step_reads(self):
        from test_internal_http import load_quality_job  # the quality job beside its own modules
        quality = load_quality_job()
        self.assertEqual(set(declared.CHECK_READS), {quality.CODE_CHANGE_TABLE, quality.CODE_SNAPSHOT_TABLE})

    def test_a_disabled_edge_grants_nothing_and_names_no_table(self):
        # W134, coordinator 2026-12-10: an edge the graph switched off runs no code, so it gives its lane no select and
        # its run no table (a disabled read of the boundaries made the pairing an input of the boundary load's cycle).
        docs = documents()
        docs[declared.GRAPH]["edges"].append({"id": "silver-x-file-to-source-x", "from": "silver-x-file", "to": "source-x",
                                              "relation": "feeds", "status": "disabled"})
        docs[declared.JOBS]["aws_jobs"][0]["pipeline_graph_edges"].append("silver-x-file-to-source-x")
        docs[declared.JOBS]["aws_jobs"].append({"id": "z_off", "dagster_group": "collect", "description": "a collector",
                                                "started_by": "schedule", "pipeline_graph_edges": ["silver-x-file-to-source-x"]})
        made = declared.lakekeeper_declaration(docs, AWS)
        self.assertEqual(made["lanes"]["x_collect"], {"select": ["silver.x_attempt"]})
        self.assertEqual(declared.job_tables(docs)["jobs"]["z_off"], [])
        docs[declared.GRAPH]["edges"][-1]["status"] = "implemented"
        self.assertEqual(declared.lakekeeper_declaration(docs, AWS)["lanes"]["x_collect"],
                         {"select": ["silver.x_attempt", "silver.x_file"]})
        self.assertEqual(declared.job_tables(docs)["jobs"]["z_off"], ["silver.x_file"])

    def test_collectors_select_what_they_read_and_the_load_writes_what_it_feeds(self):
        made = declared.lakekeeper_declaration(documents(), AWS)
        self.assertEqual(made["tables"], ["silver.x_attempt", "silver.x_file"])
        self.assertEqual(made["lanes"], {"x_collect": {"select": ["silver.x_attempt"]},
                                         "x_silver": {"write": ["silver.x_attempt", "silver.x_file"]}})
        # Only a collector's Bronze sources move their ledger rows; a load writes no Bronze.
        self.assertEqual(made["ledger_sources"], {"x_collect": ["xorkr__x_detail"]})

    def test_a_load_moves_the_ledger_of_the_bronze_it_reads_even_when_its_collector_holds_no_grant(self):
        # W121: the HUB titles collector only schedules (no grant), yet the titles load plans from the ledger rows
        # of the Bronze it reads, so those rows move with the load.
        aws = copy.deepcopy(AWS)
        aws["collect"]["lanes"]["x_silver"]["read_prefixes"] = ["bronze/source=xorkr__x_main/", "control/other/"]
        made = declared.lakekeeper_declaration(documents(), aws)
        self.assertEqual(made["ledger_sources"], {"x_collect": ["xorkr__x_detail"], "x_silver": ["xorkr__x_main"]})

    def test_a_ledger_lane_moves_its_sources_unless_it_is_paused(self):
        # W123g (c): a lane that decides what Bronze holds from the ledger (state: ledger) moves its sources' rows with
        # or without a grant, never while its lane is paused.
        docs = documents()
        docs[declared.JOBS]["aws_jobs"].append({"id": "y_collect", "dagster_group": "collect", "description": "a collector",
                                                "started_by": "schedule", "pipeline_graph_edges": []})
        aws = copy.deepcopy(AWS)
        aws["collect"]["lanes"]["y_collect"] = {"state": "ledger", "write_prefixes": ["bronze/source=yorkr__y/"],
                                               "read_prefixes": ["bronze/source=xorkr__x_profile/"]}
        made = declared.lakekeeper_declaration(docs, aws)
        self.assertEqual(made["ledger_sources"]["y_collect"], ["xorkr__x_profile", "yorkr__y"])
        self.assertNotIn("y_collect", made["lanes"])
        aws["collect"]["lanes"]["y_collect"]["paused"] = True
        self.assertNotIn("y_collect", declared.lakekeeper_declaration(docs, aws)["ledger_sources"])

    def test_a_switched_table_that_no_lane_loads_is_refused(self):
        aws = copy.deepcopy(AWS)
        del aws["collect"]["lanes"]["x_silver"]
        with self.assertRaises(declared.DefinitionError):
            declared.lakekeeper_declaration(documents(), aws)

    def test_before_any_switch_the_catalog_holds_nothing(self):
        made = declared.lakekeeper_declaration(documents(marked=False), AWS)
        self.assertEqual((made["tables"], made["lanes"], made["ledger_sources"]), ([], {}, {}))

    def test_a_service_selects_what_its_contracts_name_and_nothing_else(self):
        # Coordinator msg_9eddba484fe8 (1): the data API's catalog identity is declared the way a lane's is, select on
        # the tables it reads, from the contracts its code reads (data_api.reads), never a hand grant in Lakekeeper.
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            (root / "config").mkdir()
            (root / "config" / "index.json").write_text(
                '{"table": "silver.x_file", "parcels": {"registry": "silver.x_attempt"}}', encoding="utf-8")
            aws = {"data_api": {"catalog_principal": "data-api",
                                "reads": {"config/index.json": ["table", "parcels.registry"]}}}
            held = {"silver.x_attempt", "silver.x_file"}
            self.assertEqual(declared.service_grants(aws, held, {}, root),
                             {"data-api": {"select": ["silver.x_attempt", "silver.x_file"]}})
            # A versioned table's current table comes with it.
            self.assertEqual(declared.service_grants(aws, held, {"silver.x_file": "silver.x_file__current"}, root),
                             {"data-api": {"select": ["silver.x_attempt", "silver.x_file", "silver.x_file__current"]}})
            with self.assertRaises(declared.DefinitionError):
                declared.service_grants(aws, {"silver.x_file"}, {}, root)
            aws["data_api"]["reads"]["config/index.json"].append("parcels.unit")
            with self.assertRaises(declared.DefinitionError):
                declared.service_grants(aws, held, {}, root)
        self.assertEqual(declared.service_grants({}, held, {}), {})
        self.assertEqual(declared.lakekeeper_declaration(documents(), AWS)["services"], {})

    def test_only_a_table_lives_in_the_catalog(self):
        docs = documents()
        docs[declared.GRAPH]["nodes"][0]["catalog"] = "lakekeeper"
        with self.assertRaises(declared.DefinitionError):
            declared.lakekeeper_declaration(docs, AWS)



AWS_ONLY = {"collect": {"lanes": {**AWS["collect"]["lanes"], "x_check": {"handover": "none", "write_prefixes": []}}}}


def with_check(**fields):
    """documents() with one AWS-only job, a read-only check of the switched attempt table (commits nothing)."""
    docs = documents()
    job = {"id": "x_check", "dagster_group": "operations", "description": "a check", "commits": "nothing",
           "started_by": "schedule", "pipeline_graph_edges": ["source-x-to-silver-x-attempt", "silver-x-attempt-to-source-x"]}
    job.update(fields)
    docs[declared.JOBS]["aws_jobs"].append(job)
    return docs


class AnAwsOnlyJob(unittest.TestCase):
    """SSOT 19: every job is AWS-only, a definition's `aws_jobs`; a host field is
    refused, and it pairs with a lane that has no host copy."""

    def test_a_job_that_commits_nothing_reads_the_start_of_its_edges_and_writes_no_end(self):
        docs = with_check(dagster_group="silver")
        self.assertEqual(declared.job_tables(docs)["jobs"]["x_check"], ["silver.x_attempt"])
        made = declared.lakekeeper_declaration(docs, AWS_ONLY)
        self.assertEqual(made["lanes"]["x_check"], {"select": ["silver.x_attempt"]})
        self.assertEqual(made["lanes"]["x_silver"], {"write": ["silver.x_attempt", "silver.x_file"]})

    def test_a_job_that_commits_reads_and_writes_both_ends(self):
        docs = with_check(commits=None)
        del docs[declared.JOBS]["aws_jobs"][-1]["commits"]
        self.assertEqual(declared.job_tables(docs)["jobs"]["x_check"], ["silver.x_attempt"])
        docs[declared.JOBS]["aws_jobs"][-1]["pipeline_graph_edges"] = ["source-x-to-silver-x-file"]
        self.assertEqual(declared.job_tables(docs)["jobs"]["x_check"], ["silver.x_file"])

    def test_a_host_field_or_a_lane_with_a_host_copy_is_refused(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            declared.aws_jobs_checked(root, with_check(), AWS_ONLY)
            for fields in ({"schedule": "0 0 * * *"}, {"systemd_service": "foundation-x-check.service"},
                           {"commits": "sometimes"}, {"pipeline_graph_edges": ["no-such-edge"]},
                           {"dagster_group": "nightly"}, {"started_by": "timer"}):
                with self.assertRaises(declared.DefinitionError, msg=str(fields)):
                    declared.aws_jobs_checked(root, with_check(**fields), AWS_ONLY)
            handoff = copy.deepcopy(AWS_ONLY)
            handoff["collect"]["lanes"]["x_check"]["handover"] = "handoff"
            with self.assertRaises(declared.DefinitionError):
                declared.aws_jobs_checked(root, with_check(), handoff)

    def test_a_lane_with_no_host_copy_has_an_aws_only_job(self):
        with tempfile.TemporaryDirectory() as scratch:
            with self.assertRaises(declared.DefinitionError):
                declared.aws_jobs_checked(pathlib.Path(scratch), documents(), AWS_ONLY)

    def test_a_job_on_the_host_list_is_refused(self):
        # SSOT 19: the host was retired, so its list is empty and every job is a definition's aws_jobs.
        docs = with_check()
        docs[declared.JOBS]["jobs"] = [{"id": "x_host"}]
        with tempfile.TemporaryDirectory() as scratch:
            with self.assertRaises(declared.DefinitionError):
                declared.aws_jobs_checked(pathlib.Path(scratch), docs, AWS_ONLY)

    def test_the_host_list_holds_none_of_them(self):
        docs = with_check()
        self.assertNotIn("jobs", docs[declared.JOBS])
        self.assertIn("x_check", [job["id"] for job in declared.all_jobs(docs)])


class TheMarkerPoints(unittest.TestCase):
    """A run of the marker points' lane may commit to its own table alone, and the listings' places alone follow that table."""

    def test_the_marker_lane_writes_its_own_table_and_starts_the_listings_places_alone(self):
        lanes = json.loads((REPOSITORY / "platforms/foundation-platform/config/lakekeeper-declaration.v1.json")
                           .read_text(encoding="utf-8"))["lanes"]
        self.assertEqual(lanes["gold_parcel_marker_versions_build"]["write"],
                         ["gold.parcel_marker", "gold.parcel_marker__current"])
        self.assertEqual([name for name, grants in lanes.items() if "gold.parcel_marker" in grants.get("select", [])],
                         ["listing_place_load"])


if __name__ == "__main__":
    unittest.main()
