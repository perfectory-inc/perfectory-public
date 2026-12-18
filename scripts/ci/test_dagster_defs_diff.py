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

    def test_a_moved_code_version_or_a_running_default_is_named_and_fails_a_move(self):
        # The repository layout overhaul (coordinator 2026-12-18): a move changes no name, no code version and no
        # default status, and --same fails on any of them.
        import json
        import tempfile

        base = {"code_versions": [{"asset_key": "a", "code_version": "1"}],
                "default_status": [{"name": "s", "default_status": "STOPPED"}]}
        head = {"code_versions": [{"asset_key": "a", "code_version": "2"}],
                "default_status": [{"name": "s", "default_status": "STOPPED"},
                                   {"name": "t", "default_status": "RUNNING"}]}
        self.assertEqual(dagster_defs_diff.diff(base, head), [
            "### code_versions: +0 -0 ~1",
            "- changed `a`: code_version: '1' -> '2'",
            "### default_status: +1 -0 ~0",
            "- added `t`",
        ])
        with tempfile.TemporaryDirectory() as directory:
            paths = []
            for name, value in (("base", {}), ("head", {}), ("base-list", base), ("head-list", base)):
                path = pathlib.Path(directory) / f"{name}.json"
                path.write_text(json.dumps(value), encoding="utf-8")
                paths.append(str(path))
            self.assertEqual(dagster_defs_diff.main(["x", "--same", *paths]), 0)
            pathlib.Path(paths[3]).write_text(json.dumps(head), encoding="utf-8")
            self.assertEqual(dagster_defs_diff.main(["x", "--same", *paths]), 1)
            self.assertEqual(dagster_defs_diff.main(["x", *paths]), 0, "a review aid without --same")

    def test_a_long_list_is_counted_past_its_first_entries(self):
        base = {"code_versions": [{"asset_key": f"a{n:03}", "code_version": "1"} for n in range(40)]}
        head = {"code_versions": [{"asset_key": f"a{n:03}", "code_version": "2"} for n in range(40)]}
        lines = dagster_defs_diff.diff(base, head)
        self.assertEqual((len(lines), lines[-1]), (1 + dagster_defs_diff.SHOWN + 1, "- ... and 10 more"))


if __name__ == "__main__":
    unittest.main()
