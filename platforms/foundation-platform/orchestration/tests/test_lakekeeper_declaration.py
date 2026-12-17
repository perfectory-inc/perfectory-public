"""What the Lakekeeper catalog holds is generated from the pipeline graph (root ADR-0624 §2, ADR-0626 §9; W109e).

scripts/catalog/declared_definitions.py lakekeeper_declaration: the tables a definition marks `catalog: lakekeeper`,
each AWS lane's grants on them (select on a table its edges read, write on a table its load feeds) and the Bronze
sources whose ledger rows move with those lanes. What failing this prevents: the first switch found that a host job
touching a switched table would, under the table's final name, make a stray table in the old catalog and have its
collectors ask their sources' whole history again (about 3,200 requests to factory-on), so such a job is refused at
generation, and a switched table that no lane loads would stand empty.
"""

from __future__ import annotations

import copy
import importlib.util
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


def documents(collector_enabled=False, load_enabled=False, marked=True):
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
        {"id": "x_collect", "dagster_group": "collect", "enabled": collector_enabled,
         "pipeline_graph_edges": [edge["id"] for edge in edges]},
        {"id": "x_silver", "dagster_group": "silver", "enabled": load_enabled,
         "pipeline_graph_edges": [edges[0]["id"], edges[1]["id"]]},
    ]
    return {declared.GRAPH: {"nodes": nodes, "edges": edges}, declared.JOBS: {"jobs": jobs}, declared.R2: {}}


def with_bake(**fields):
    """documents() with a by-PNU lane `x-kind` whose bake serves silver.x_file (a Gold in production)."""
    docs = documents(load_enabled=False)
    docs[declared.R2] = {"by_pnu_lanes": {"x-kind": {"kind": "x", "section": "x"}}}
    docs[declared.GRAPH]["nodes"].append({"id": "x-kind-by-pnu-section-packs", "type": "serving_surface"})
    docs[declared.GRAPH]["edges"].append({"id": "silver-x-file-to-x-kind-by-pnu-section-packs", "from": "silver-x-file",
                                          "to": "x-kind-by-pnu-section-packs", "relation": "feeds"})
    job = {"id": "x_bake", "dagster_group": "gold", "enabled": False, "systemd_service": None, "commits": "as_it_goes",
           "pipeline_graph_edges": ["silver-x-file-to-x-kind-by-pnu-section-packs"]}
    job.update(fields)
    docs[declared.JOBS]["jobs"].append(job)
    return docs


AWS = {"collect": {"lanes": {
    "x_collect": {"write_prefixes": ["bronze/source=xorkr__x_detail/", "media/display/"]},
    "x_silver": {"write_prefixes": ["control/media_index/silver/x_file/"]},
}}}


class TheDeclaration(unittest.TestCase):

    def test_a_by_pnu_bake_pins_what_it_serves_and_loads_nothing(self):
        # 2026-12-10 (W129): six bakes holding select alone were refused 403 on the tag that pins the Gold they
        # serve (root ADR-0146 §2). The pin is its own grant, not `write`, which names the table's one load.
        aws = {"collect": {"lanes": {**AWS["collect"]["lanes"], "x_bake": {"write_prefixes": ["serving/x/"]}}}}
        made = declared.lakekeeper_declaration(with_bake(), aws)
        self.assertEqual(made["lanes"]["x_bake"], {"select": ["silver.x_file"], "pin": ["silver.x_file"]})
        self.assertEqual(made["lanes"]["x_silver"], {"write": ["silver.x_attempt", "silver.x_file"]})
        self.assertNotIn("pin", declared.lakekeeper_declaration(with_bake(commits="nothing"), aws)["lanes"]["x_bake"])
    def test_a_disabled_edge_grants_nothing_and_names_no_table(self):
        # W134, coordinator 2026-12-10: an edge the graph switched off runs no code, so it gives its lane no select and
        # its run no table (a disabled read of the boundaries made the pairing an input of the boundary load's cycle).
        docs = documents()
        docs[declared.GRAPH]["edges"].append({"id": "silver-x-file-to-source-x", "from": "silver-x-file", "to": "source-x",
                                              "relation": "feeds", "status": "disabled"})
        docs[declared.JOBS]["jobs"][0]["pipeline_graph_edges"].append("silver-x-file-to-source-x")
        docs[declared.JOBS]["jobs"].append({"id": "z_off", "dagster_group": "collect", "enabled": False,
                                            "pipeline_graph_edges": ["silver-x-file-to-source-x"]})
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
        # of the Bronze it reads (ADR-0626 §4), so those rows move with the load.
        aws = copy.deepcopy(AWS)
        aws["collect"]["lanes"]["x_silver"]["read_prefixes"] = ["bronze/source=xorkr__x_main/", "control/other/"]
        made = declared.lakekeeper_declaration(documents(), aws)
        self.assertEqual(made["ledger_sources"], {"x_collect": ["xorkr__x_detail"], "x_silver": ["xorkr__x_main"]})

    def test_a_ledger_lane_moves_its_sources_in_the_release_that_turns_its_host_writer_off(self):
        # W123g (c): a lane that decides what Bronze holds from the ledger (state: ledger) moves its sources' rows with
        # or without a grant, once it runs on AWS: never while its host job still writes them (the export would
        # refuse), never while its lane is paused.
        docs = documents()
        docs[declared.JOBS]["jobs"].append({"id": "y_collect", "dagster_group": "collect", "enabled": False,
                                            "pipeline_graph_edges": []})
        aws = copy.deepcopy(AWS)
        aws["collect"]["lanes"]["y_collect"] = {"state": "ledger", "write_prefixes": ["bronze/source=yorkr__y/"],
                                               "read_prefixes": ["bronze/source=xorkr__x_profile/"]}
        made = declared.lakekeeper_declaration(docs, aws)
        self.assertEqual(made["ledger_sources"]["y_collect"], ["xorkr__x_profile", "yorkr__y"])
        self.assertNotIn("y_collect", made["lanes"])
        docs[declared.JOBS]["jobs"][-1]["enabled"] = True
        self.assertNotIn("y_collect", declared.lakekeeper_declaration(docs, aws)["ledger_sources"])
        docs[declared.JOBS]["jobs"][-1]["enabled"] = False
        aws["collect"]["lanes"]["y_collect"]["paused"] = True
        self.assertNotIn("y_collect", declared.lakekeeper_declaration(docs, aws)["ledger_sources"])

    def test_a_host_job_that_touches_a_switched_table_is_refused(self):
        for enabled in ({"collector_enabled": True}, {"load_enabled": True}):
            with self.assertRaises(declared.DefinitionError, msg=str(enabled)):
                declared.lakekeeper_declaration(documents(**enabled), AWS)

    def test_a_host_collector_that_only_feeds_a_switched_table_couples_nothing(self):
        # W121f B3 (coordinator 2026-12-03): the rt.molit collector writes Bronze only and stays on the host (the
        # provider refuses AWS addresses) while its Silver load moves; its edge into the table is the load's lineage.
        # A collector that reads a switched table (the schedules edge above) and a load that feeds one stay refused.
        docs = documents(collector_enabled=True)
        docs[declared.JOBS]["jobs"][0]["pipeline_graph_edges"] = ["source-x-to-silver-x-attempt"]
        made = declared.lakekeeper_declaration(docs, AWS)
        self.assertNotIn("x_collect", made["lanes"])
        docs[declared.JOBS]["jobs"][1]["enabled"] = True
        with self.assertRaises(declared.DefinitionError):
            declared.lakekeeper_declaration(docs, AWS)

    def test_a_job_on_but_not_run_by_the_host_couples_nothing(self):
        # W109f: under host_scope collection an enabled Gold (derived) reading a switched table does not run on the
        # host, so it does not hold the switch back; it moves later and reads the catalog then (coordinator
        # 2026-11-29). The same job is refused when the host runs everything.
        docs = documents()
        docs[declared.GRAPH]["nodes"].append({"id": "gold-x", "type": "gold_table", "table_name": "gold.x"})
        docs[declared.GRAPH]["edges"].append(
            {"id": "silver-x-file-to-gold-x", "from": "silver-x-file", "to": "gold-x", "relation": "feeds"})
        docs[declared.JOBS]["jobs"].append({"id": "x_gold", "dagster_group": "gold", "enabled": True,
                                            "pipeline_graph_edges": ["silver-x-file-to-gold-x"]})
        docs[declared.JOBS]["host_scope"] = "collection"
        made = declared.lakekeeper_declaration(docs, AWS)
        self.assertNotIn("x_gold", made["lanes"])
        docs[declared.JOBS]["host_scope"] = "all"
        with self.assertRaises(declared.DefinitionError):
            declared.lakekeeper_declaration(docs, AWS)

    def test_a_switched_table_that_no_lane_loads_is_refused(self):
        aws = copy.deepcopy(AWS)
        del aws["collect"]["lanes"]["x_silver"]
        with self.assertRaises(declared.DefinitionError):
            declared.lakekeeper_declaration(documents(), aws)

    def test_before_any_switch_the_catalog_holds_nothing(self):
        made = declared.lakekeeper_declaration(documents(collector_enabled=True, load_enabled=True, marked=False), AWS)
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
            # A versioned table's current table comes with it (root ADR-0656).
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
           "pipeline_graph_edges": ["source-x-to-silver-x-attempt", "silver-x-attempt-to-source-x"], "started_by": "inputs"}
    job.update(fields)
    docs[declared.JOBS]["aws_jobs"] = [job]
    return docs


class AnAwsOnlyJob(unittest.TestCase):
    """Root ADR-0623 note 2026-12-02 (coordinator): by the end of the move every job is AWS-only, so the registry takes
    a job with no host unit: a definition's `aws_jobs`, generated beside the host's jobs, which no host reader reads;
    a host field or a unit left for one is refused, and it pairs with a lane that has no host copy."""

    def test_a_job_that_commits_nothing_reads_the_start_of_its_edges_and_writes_no_end(self):
        docs = with_check(dagster_group="silver")
        self.assertEqual(declared.job_tables(docs)["jobs"]["x_check"], ["silver.x_attempt"])
        made = declared.lakekeeper_declaration(docs, AWS_ONLY)
        self.assertEqual(made["lanes"]["x_check"], {"select": ["silver.x_attempt"]})
        self.assertEqual(made["lanes"]["x_silver"], {"write": ["silver.x_attempt", "silver.x_file"]})

    def test_a_job_that_commits_reads_and_writes_both_ends(self):
        docs = with_check(commits=None)
        del docs[declared.JOBS]["aws_jobs"][0]["commits"]
        self.assertEqual(declared.job_tables(docs)["jobs"]["x_check"], ["silver.x_attempt"])
        docs[declared.JOBS]["aws_jobs"][0]["pipeline_graph_edges"] = ["source-x-to-silver-x-file"]
        self.assertEqual(declared.job_tables(docs)["jobs"]["x_check"], ["silver.x_file"])

    def test_a_host_field_a_unit_left_or_a_lane_with_a_host_copy_is_refused(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = pathlib.Path(scratch)
            declared.aws_jobs_checked(root, with_check(), AWS_ONLY)
            for fields in ({"schedule": "0 0 * * *"}, {"systemd_service": "foundation-x-check.service"},
                           {"commits": "at_end"}, {"pipeline_graph_edges": ["no-such-edge"]},
                           {"dagster_group": "nightly"}, {"started_by": "cron"}):
                with self.assertRaises(declared.DefinitionError, msg=str(fields)):
                    declared.aws_jobs_checked(root, with_check(**fields), AWS_ONLY)
            handoff = copy.deepcopy(AWS_ONLY)
            handoff["collect"]["lanes"]["x_check"]["handover"] = "handoff"
            with self.assertRaises(declared.DefinitionError):
                declared.aws_jobs_checked(root, with_check(), handoff)
            unit = root / declared.SYSTEMD / "foundation-x-check.service"
            unit.parent.mkdir(parents=True)
            unit.write_text("[Unit]" + chr(10), encoding="utf-8")
            with self.assertRaises(declared.DefinitionError) as raised:
                declared.aws_jobs_checked(root, with_check(), AWS_ONLY)
            self.assertIn("has no host unit", str(raised.exception))

    def test_a_lane_with_no_host_copy_has_an_aws_only_job(self):
        with tempfile.TemporaryDirectory() as scratch:
            with self.assertRaises(declared.DefinitionError):
                declared.aws_jobs_checked(pathlib.Path(scratch), documents(), AWS_ONLY)

    def test_a_lane_with_no_host_copy_may_keep_its_host_job_switched_off_for_one_release(self):
        # W101c 2026-12-02: the activation refuses a release that drops an enabled job, so a host job leaves in two
        # releases: off first, then moved. Its lane may have no host copy already; a host job that runs is refused.
        lanes = {"collect": {"lanes": {**AWS["collect"]["lanes"], "x_collect": {"handover": "none", "write_prefixes": []}}}}
        with tempfile.TemporaryDirectory() as scratch:
            declared.aws_jobs_checked(pathlib.Path(scratch), documents(collector_enabled=False), lanes)
            with self.assertRaises(declared.DefinitionError):
                declared.aws_jobs_checked(pathlib.Path(scratch), documents(collector_enabled=True), lanes)

    def test_the_host_list_holds_none_of_them(self):
        docs = with_check()
        self.assertNotIn("x_check", [job["id"] for job in docs[declared.JOBS]["jobs"]])
        self.assertIn("x_check", [job["id"] for job in declared.all_jobs(docs)])


if __name__ == "__main__":
    unittest.main()
