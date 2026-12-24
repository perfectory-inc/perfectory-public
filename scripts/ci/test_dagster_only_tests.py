import unittest

import dagster_only_tests

FILE = '''
@unittest.skipIf(dagster is None, "not installed here")
class Whole(unittest.TestCase):
    def test_a(self): ...

@unittest.skipUnless(shutil.which("bash"), "no bash here")
class Mixed(unittest.TestCase):
    @unittest.skipIf(lanes is None, "Dagster is not installed here")
    def test_decorated(self): ...
    def test_in_its_body(self):
        self.skipTest("Dagster is installed in CI")
    def test_reads_the_dagster_contract(self): ...
'''


class DagsterOnlyTests(unittest.TestCase):
    def test_what_skips_for_want_of_dagster_is_listed_and_nothing_else(self):
        self.assertEqual(list(dagster_only_tests.node_ids("t.py", FILE)),
                         ["t.py::Whole", "t.py::Mixed::test_decorated", "t.py::Mixed::test_in_its_body"])


if __name__ == "__main__":
    unittest.main()
