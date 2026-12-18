import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import dagster_defs_diff  # noqa: E402


class DefinitionsDiff(unittest.TestCase):
    def test_same_definitions_say_nothing(self):
        defs = {"assets": [{"asset_key": "a", "dependency_keys": ["b"]}], "sensors": [{"name": "s"}]}
        self.assertEqual(dagster_defs_diff.diff(defs, defs), [])

    def test_a_new_sensor_and_a_moved_condition_are_named(self):
        base = {"assets": [{"asset_key": "a", "dependency_keys": ["b", "c"],
                            "automation_condition": {"label": "eager"}}], "sensors": [{"name": "s"}]}
        head = {"assets": [{"asset_key": "a", "dependency_keys": ["c", "b"],
                            "automation_condition": {"label": "on_cron"}}], "sensors": [{"name": "s"}, {"name": "t"}]}
        self.assertEqual(dagster_defs_diff.diff(base, head), [
            "### assets: +0 -0 ~1",
            "- changed `a`: automation_condition: 'eager' -> 'on_cron'",
            "### sensors: +1 -0 ~0",
            "- added `t`",
        ])


if __name__ == "__main__":
    unittest.main()
