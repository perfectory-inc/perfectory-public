import json
import unittest

from foundation_dagster import acceptance_gates


class AcceptanceGatesTest(unittest.TestCase):
    def test_a_threshold_compares_by_its_declared_operator(self) -> None:
        bound = acceptance_gates.threshold("gold_versions_changed_key_share", "changed_key_share")
        self.assertEqual(bound.operator, "mustBeLessOrEqualTo")
        self.assertTrue(bound.admits(bound.value))
        self.assertFalse(bound.admits(bound.value + 0.01))
        self.assertEqual(str(bound), f"<= {bound.value:g}")

    def test_a_strict_bound_refuses_its_own_value(self) -> None:
        bound = acceptance_gates.threshold("parcel_source_resolution", "resolved_share_drop")
        self.assertEqual(bound.operator, "mustBeLessThan")
        self.assertFalse(bound.admits(bound.value))

    def test_an_argument_is_its_value(self) -> None:
        self.assertEqual(acceptance_gates.argument("real_transaction_unmasked_lot_link", "min_unmasked_lots"), 50)

    def test_a_gate_keyed_by_table_falls_back_to_its_default(self) -> None:
        declared = acceptance_gates.thresholds("gold_row_loss")
        default = acceptance_gates.gate("gold_row_loss")["implementation"]["default"]
        for table, own in acceptance_gates.thresholds("silver_history_shrink").items():
            self.assertEqual(acceptance_gates.threshold_for("silver_history_shrink", table), own)
        self.assertEqual(acceptance_gates.threshold_for("gold_row_loss", "gold.no_such_kind"), declared[default])
        with self.assertRaisesRegex(KeyError, "no default"):
            acceptance_gates.threshold_for("silver_history_shrink", "gold.no_such_table")

    def test_a_gate_is_a_check_of_the_tables_it_names_and_blocks_when_it_refuses(self) -> None:
        self.assertIn("silver.port", acceptance_gates.tables("data_go_kr_file_shrink"))
        self.assertEqual(acceptance_gates.tables("table_rows_by_sido"), (), "judged over every table, so it names none")
        self.assertEqual(acceptance_gates.on_table("silver.port"), ["data_go_kr_file_shrink"])
        self.assertTrue(acceptance_gates.blocking("data_go_kr_file_shrink"))
        self.assertFalse(acceptance_gates.blocking("parcel_source_resolution"), "a warning only shows")
        metadata = acceptance_gates.check_metadata("data_go_kr_file_shrink")
        self.assertEqual(metadata["acceptance_gate"], "data_go_kr_file_shrink")
        self.assertIn("reason", metadata["acceptance_gate_thresholds"]["shrink_share"])

    def test_an_undeclared_gate_or_number_is_an_error_not_a_default(self) -> None:
        with self.assertRaisesRegex(KeyError, "no acceptance gate 'no_such_gate'"):
            acceptance_gates.gate("no_such_gate")
        with self.assertRaisesRegex(KeyError, "declares no threshold 'no_such_bound'"):
            acceptance_gates.threshold("table_rows_by_sido", "no_such_bound")
        with self.assertRaisesRegex(KeyError, "declares no argument 'no_such_argument'"):
            acceptance_gates.argument("table_rows_by_sido", "no_such_argument")

    def test_every_gate_is_read_where_the_list_says_and_names_real_tables(self) -> None:
        root = acceptance_gates.PATH.parents[2]
        tables = json.loads((acceptance_gates.PATH.parent / "industrial_complex_lakehouse_contracts.json")
                            .read_text(encoding="utf-8"))["contracts"]
        for gate in json.loads(acceptance_gates.PATH.read_text(encoding="utf-8"))["gates"]:
            with self.subTest(gate["id"]):
                read = gate["implementation"]
                for path in read["evaluatedBy"]:
                    self.assertIn(f'"{gate["id"]}"', (root / path).read_text(encoding="utf-8"), path)
                self.assertLessEqual(set(read.get("tables", [])), set(tables))
                acceptance_gates.thresholds(gate["id"])


if __name__ == "__main__":
    unittest.main()
