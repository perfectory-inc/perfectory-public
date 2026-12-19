"""The measured headerless HUB layout and its Silver consumer must agree."""

import json
from pathlib import Path
import sys
import unittest

SPARK = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SPARK / "jobs"))
from platform_contracts import load_lakehouse_contract, spark_sql_type  # noqa: E402

class ApartmentPriceContractTest(unittest.TestCase):
    def test_measured_layout_and_consumed_positions(self):
        path = SPARK.parents[2] / "datasets/silver/building-register-apartment-price/hub-building-register-apartment-price-source-objects.json"
        self.assertTrue(path.is_file(), "the HUB layout contract is missing")
        c = json.loads(path.read_text(encoding="utf-8"))
        self.assertEqual(c["schema_version"], 1)
        self.assertEqual(c["column_count"], 25)
        self.assertEqual(c["inner_file"], "mart_djy_08.txt")
        self.assertEqual((c["encoding"], c["csv_delimiter"], c["has_header"]), ("utf-8", "|", False))
        self.assertEqual({k: v["index"] for k, v in c["columns"].items()}, {
            "mgmt_key": 0, "sigungu_cd": 8, "bjdong_cd": 9, "san_gubun": 10,
            "bonbeon": 11, "bubeon": 12, "base_date": 22, "price_won": 23, "notice_date": 24,
        })
        self.assertTrue(all(v["meaning"] for v in c["columns"].values()))
        # One exporter (hub_register_silver_export) writes every HUB lane that names a handoff suffix, so the suffix
        # is read from the contracts, never pinned here: each of them names the same one.
        layouts = (json.loads(p.read_text(encoding="utf-8"))
                   for p in [*(SPARK.parent / "contracts").glob("hub-*-source-objects.json"),
                             *(SPARK.parents[2] / "datasets").rglob("hub-*-source-objects.json")])
        self.assertEqual({x["handoff_suffix"] for x in layouts if "handoff_suffix" in x}, {c["handoff_suffix"]})

    def test_the_release_is_the_ledgers_not_the_contracts(self):
        # Root ADR-0169 §2: the contract keeps rules; which month loads is the Bronze ledger's.
        c = json.loads((SPARK.parents[2] / "datasets/silver/building-register-apartment-price/hub-building-register-apartment-price-source-objects.json").read_text(encoding="utf-8"))
        for hand_picked in ("selected_vintage", "objects", "granularity_counts"):
            self.assertNotIn(hand_picked, c)
        lane = c["silver_refresh"]
        # Root ADR-0317 §5.3: the lane compares by (mgmt_key, base_date) into the table, which has the versions
        # shape under the entity's name (root ADR-0626 rule 7).
        self.assertEqual(lane["table"], "silver.building_register_apartment_price")
        self.assertEqual(lane["roles"], {"source": c["source"].removeprefix("bronze/source=")})
        self.assertNotIn("load", lane)
        self.assertEqual(lane["compare"]["content_columns"], ["sigungu_cd", "bjdong_cd", "san_gubun", "bonbeon", "bubeon",
                                                             "price_won", "notice_date", "pnu", "raw_columns"])

    def test_silver_retains_raw_array_and_loads_each_part_once(self):
        c = load_lakehouse_contract("silver.building_register_apartment_price")
        columns = {x["name"]: x for x in c["columns"]}
        self.assertEqual(columns["raw_columns"]["logical_type"], "array<string>")
        self.assertTrue(columns["raw_columns"]["required"])
        self.assertFalse(columns["pnu"]["required"])
        self.assertEqual(c["partition_spec"], ["vintage"])
        self.assertEqual(c["load"]["column"], "source_part_id")
        self.assertTrue(columns["source_record_id"]["required"])
        self.assertTrue(columns["source_line_number"]["required"])
        self.assertEqual(spark_sql_type("array<string>"), "ARRAY<STRING>")


if __name__ == "__main__":
    unittest.main()
