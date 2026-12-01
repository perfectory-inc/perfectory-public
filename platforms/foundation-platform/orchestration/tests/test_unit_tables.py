"""Every job's run carries its list of lakehouse tables, from its edges, on the host and on AWS (root ADR-0624 A1).

What real incident does failing this prevent? W109f (2026-11-28): 124 table reads only code named (the
place-identity inputs of five Silver loads, the 시군구 crosswalk of 22 HUB exports, the 시도 list of 11 land lanes),
three of them in loads that run on the host. A switch the generator judged safe would have left them reading the old
catalog's frozen copy. With the list, a read no edge names fails its first run (the publisher's AllowedTables).
"""

import importlib.util
import json
import pathlib
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
REPOSITORY = PLATFORM.parents[1]
SCRIPT = REPOSITORY / "scripts/ci/unit_tables.py"

spec = importlib.util.spec_from_file_location("unit_tables", SCRIPT)
unit_tables = importlib.util.module_from_spec(spec)
spec.loader.exec_module(unit_tables)


class EveryJobUnitCarriesItsTables(unittest.TestCase):
    def test_the_committed_drop_ins_are_what_the_edges_say(self):
        self.assertEqual(unit_tables.problems(REPOSITORY), [])

    def test_a_host_load_with_a_hidden_read_now_names_it(self):
        listed = unit_tables.expected(REPOSITORY)["foundation-court-auction-silver-load.service"]
        for table in ("reference.legal_dong_code_change", "reference.legal_dong_code_snapshot",
                      "silver.parcel_boundaries", "silver.building_register_titles", "silver.court_auction_item"):
            self.assertIn(table, listed)

    def test_an_empty_list_is_rendered_as_a_list_and_a_stray_drop_in_is_removed(self):
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            (root / unit_tables.UNITS / "foundation-gone.service.d").mkdir(parents=True)
            (root / unit_tables.UNITS / "foundation-gone.service.d" / unit_tables.DROPIN).write_text("x")
            (root / unit_tables.JOBS).parent.mkdir(parents=True, exist_ok=True)
            (root / unit_tables.JOBS).write_text(json.dumps(
                {"jobs": [{"id": "sweep", "systemd_service": "foundation-sweep.service"}]}))
            (root / unit_tables.JOB_TABLES).write_text(json.dumps({"jobs": {"sweep": []}}))
            self.assertEqual(len(unit_tables.problems(root)), 2)
            unit_tables.write(root)
            self.assertEqual(unit_tables.problems(root), [])
            rendered = (root / unit_tables.UNITS / "foundation-sweep.service.d" / unit_tables.DROPIN).read_text()
            self.assertTrue(rendered.endswith(f"Environment={unit_tables.ENV}=\n"))
            self.assertFalse((root / unit_tables.UNITS / "foundation-gone.service.d").exists())


if __name__ == "__main__":
    unittest.main()
