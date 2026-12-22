"""The boto3 stand-in of the Dagster tests takes away only what it put in (fake_aws.py)."""

import importlib
import pathlib
import sys
import unittest

from fake_aws import fake_boto3


class OnlyBoto3IsPutBack(unittest.TestCase):
    def test_a_module_first_imported_under_it_stays_and_boto3_is_as_before(self):
        before = sys.modules.get("boto3")
        first = "wave"  # a module of the standard library nothing here imports
        sys.modules.pop(first, None)
        with fake_boto3():
            self.assertIsNot(sys.modules["boto3"], before)
            imported = importlib.import_module(first)
        self.assertIs(sys.modules[first], imported)
        self.assertIs(sys.modules.get("boto3"), before)

    def test_no_dagster_test_puts_all_of_sys_modules_back(self):
        # It drops the Dagster modules a run imported first, and which test then fails hangs on the runner's order.
        tests = pathlib.Path(__file__).parent.glob("test_dagster_*.py")
        rolled_back = "patch.dict(" + "sys.modules"
        self.assertEqual([path.name for path in tests if rolled_back in path.read_text(encoding="utf-8")], [])


if __name__ == "__main__":
    unittest.main()
