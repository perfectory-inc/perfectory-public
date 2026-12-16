import sys
import unittest
from pathlib import Path

JOBS_DIR = Path(__file__).resolve().parents[1] / "jobs"
sys.path.insert(0, str(JOBS_DIR))

import acceptance_gates  # noqa: E402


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
        self.assertEqual(acceptance_gates.threshold_for("gold_row_loss", "gold.parcel_panel"), declared["gold.parcel_panel"])
        self.assertEqual(acceptance_gates.threshold_for("gold_row_loss", "gold.no_such_kind"), declared[default])
        with self.assertRaisesRegex(KeyError, "no default"):
            acceptance_gates.threshold_for("gold_unit_price_history_shrink", "gold.no_such_table")

    def test_a_gate_is_a_check_of_the_tables_it_names_and_blocks_when_it_refuses(self) -> None:
        self.assertIn("silver.real_transaction", acceptance_gates.tables("real_transaction_unmasked_lot_link"))
        self.assertEqual(acceptance_gates.tables("write_amplification"), (), "judged over the catalog, by no writing run")
        self.assertEqual(acceptance_gates.on_table("silver.real_transaction"),
                         ["parcel_source_resolution", "real_transaction_unmasked_lot_link"])
        self.assertTrue(acceptance_gates.blocking("real_transaction_unmasked_lot_link"))
        self.assertFalse(acceptance_gates.blocking("parcel_source_resolution"), "a warning only shows")
        metadata = acceptance_gates.check_metadata("legal_dong_full_table_size")
        self.assertEqual(metadata["acceptance_gate"], "legal_dong_full_table_size")
        self.assertIn("reason", metadata["acceptance_gate_thresholds"]["shrink_share"])

    def test_an_undeclared_gate_or_number_is_an_error_not_a_default(self) -> None:
        with self.assertRaisesRegex(KeyError, "no acceptance gate 'no_such_gate'"):
            acceptance_gates.gate("no_such_gate")
        with self.assertRaisesRegex(KeyError, "declares no threshold 'no_such_bound'"):
            acceptance_gates.threshold("write_amplification", "no_such_bound")
        with self.assertRaisesRegex(KeyError, "declares no argument 'no_such_argument'"):
            acceptance_gates.argument("write_amplification", "no_such_argument")


if __name__ == "__main__":
    unittest.main()
