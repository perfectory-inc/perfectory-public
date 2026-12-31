"""The two jobs of the tables' move to AWS Glue's catalog, run by Dagster (orchestration/foundation_dagster/table_move.py).

What failing this prevents: a run that ends well though a table did not come, or whose Spark task writes at the catalog in
use. Nothing here reaches AWS."""

import base64
import gzip
import json
import types
import unittest
from unittest import mock

try:
    import dagster
except ImportError:  # pragma: no cover - CI installs it
    dagster = None

from foundation_dagster import collect_lane, maintenance, table_move

CONTRACT = collect_lane.contract()
TABLE = "silver.building_permit_annex_parking"
TRIAL = f"{TABLE}_smoke"


@unittest.skipIf(dagster is None, "dagster is not installed")
class TheJobsSayWhatDidNotCome(unittest.TestCase):
    def ran(self, name, words, **standing):
        [job] = [each for each in table_move.jobs(CONTRACT) if each.name == name]
        self.assertEqual(job.run_tags[collect_lane.KIND_TAG], table_move.NAME)
        with mock.patch.multiple(**standing):
            return job.execute_in_process(raise_on_error=False, run_config=table_move.run_config(
                {"tables": words, "job": name.removeprefix("table_move_")}))

    def test_a_copy_that_lacks_a_table_fails(self):
        for refused in ([], ["silver.a: not copied"]):
            asked = []
            result = self.ran("table_move_job", [TABLE], target=table_move,
                              copy=lambda words, platform, log, refused=refused, asked=asked: asked.append(words) or refused)
            self.assertEqual((result.success, asked), (not refused, [[TABLE]]))

    def test_the_reshape_is_sparks_at_glue_on_the_names_there_and_a_table_that_failed_fails_it(self):
        for failed in ([], [TRIAL]):
            asked = []

            def spark(context, tables, platform, held, plan, failed=failed, asked=asked):
                asked.append((tables, plan))
                done = dagster.MaterializeResult(asset_key=maintenance.maintenance_key(TRIAL), metadata={
                    "reshape": dagster.MetadataValue.json({"rows": [{"order": 2}]})})
                return types.SimpleNamespace(get_results=lambda implicit_materializations: [] if failed else [done],
                                             get_custom_messages=lambda: [{"failed": failed}])

            result = self.ran("table_move_reshape", [f"{TABLE}={TRIAL}"], target=maintenance, run_spark=spark)
            self.assertEqual(result.success, not failed)
            [(tables, plan)] = asked
            self.assertEqual((tables, plan["tables"], plan["steps"], plan["glue"]),
                             ([TRIAL], [TRIAL], ["reshape"], CONTRACT["region"]))
            json.dumps(plan)

    def test_the_reconcile_is_tried_at_glue_on_the_tables_of_their_own_name_and_one_that_refused_fails_it(self):
        for code in (0, 1):
            asked = []

            def publisher(command, *arguments, env, code=code, asked=asked):
                asked.append((command, arguments, env))
                return types.SimpleNamespace(returncode=code)

            result = self.ran("table_move_reconcile", [TABLE, f"{TABLE}={TRIAL}"], target=table_move, publisher=publisher)
            self.assertEqual(result.success, not code)
            [(command, arguments, env)] = asked
            self.assertEqual((command, arguments), ("reconcile-lakehouse-tables", ()))
            declaration = json.loads(gzip.decompress(base64.b64decode(env.pop("LAKEHOUSE_RECONCILE_DECLARATION"))))
            self.assertEqual(env, collect_lane.glue_client(CONTRACT))
            self.assertEqual((declaration["tables"], declaration["drift"], declaration["lanes"]), ([TABLE], "report", {}))


if __name__ == "__main__":
    unittest.main()
