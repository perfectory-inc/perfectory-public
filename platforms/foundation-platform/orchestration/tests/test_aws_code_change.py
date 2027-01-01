"""A lane's own code change (code_change.py; coordinator 2026-12-18): one rule for every lane started by its inputs,
and one Rust part (foundation_publisher_core::code_change) that each command reads to decide what the new version owes.
Dagster-free: it runs on the default CI runner."""

import collections
import json
import pathlib
import re
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
from foundation_dagster import code_change  # noqa: E402
from foundation_dagster import code_versions  # noqa: E402
from foundation_dagster import collect_lane  # noqa: E402

PART = "crates/publisher/foundation-publisher-core/src/code_change.rs"
# A command decides with the shared part: it asks what a version owes or whether a build moved, or reads the version a
# run rebuilds under. A lane decides when a module it runs calls the part, or names an item (a function, or a type with
# its impl blocks) whose own code calls it: the shared Silver plan's TablePass (silver_load_lane).
DECIDES = re.compile(r"\bcode_change::(?:owed|moved|whole|rebuild)\(|\.is_owed\(")
# The lanes started by their inputs that do not decide with the shared part, by command: (count, why not). A new lane
# decides with the part or names itself here.
OTHERWISE = {
    # Their version moves with modules no tile reads (auctions, deals, search names). An archive is listed under its rows
    # and its recipe instead, and the prefixes' own version is those files' digest (tile_lane.PARTITION_SHAPE).
    "run-tile-step": (4, "the archive is listed under its content"),
    "switch-serving-edition": (1, "it builds nothing: other lanes built what it puts in service"),
    # Each of its sections is an asset of its own version, and a run brings up several at once.
    "sync-land-sections": (1, "the list of a section's files names the version that built them"),
}


def body(text, item):
    """The code of function `item` and of type `item`'s impl blocks in `text` (comments and strings already out)."""
    found = []
    for match in re.finditer(rf"\bfn\s+{item}\b[^{{;]*\{{|\bimpl\b[^{{;]*\b{item}\b[^{{;]*\{{", text):
        depth, end = 1, match.end()
        while depth and end < len(text):
            depth += {"{": 1, "}": -1}.get(text[end], 0)
            end += 1
        found.append(text[match.start():end])
    return "".join(found)


def adopts(lanes):
    """{lane: whether a module it runs decides with the shared part}, for each lane started by its inputs. A versions
    build counts by the module that builds it (the build registry's runner, kind_versions_build, or the command's own),
    not by its stage or the runner that starts it (gold_versions_lane): that module compares the code versions. So does a
    lane that loads dataset folders from Bronze by the module that loads them, not by the folders' engine."""
    texts = {}

    def text(relative):
        if relative not in texts:
            texts[relative] = code_versions.code_text((PLATFORM / relative).read_text(encoding="utf-8"))
        return texts[relative]

    sources = [path.relative_to(PLATFORM).as_posix() for path in PLATFORM.rglob("*.rs")
               if "target" not in path.parts and not code_versions.TEST_FILE.search(path.as_posix())]
    deciders = {pathlib.PurePosixPath(each).stem: each for each in sources if each != PART and DECIDES.search(text(each))}
    named = re.compile(rf"\b({'|'.join(sorted(deciders))})::([A-Za-z_][A-Za-z0-9_]*)")

    def decides(relative):
        own = text(relative)
        return bool(DECIDES.search(own)) or any(DECIDES.search(body(text(deciders[stem]), item))
                                                for stem, item in named.findall(code_versions._expand(own)))

    of_objects = (code_versions.ENTRY_CRATE, (pathlib.PurePosixPath(code_versions.OBJECT_LANES).stem,))
    found = {}
    for name, lane in lanes.items():
        if not collect_lane.started_by_inputs(lane):
            continue
        build = lane.get("environment", {}).get(code_versions.SELECTOR)
        modules = ({(code_versions.ENTRY_CRATE, code_versions.KIND_REGISTRY_PARENT)}
                   if build in {**code_versions._kind_stages(PLATFORM), **code_versions._kind_folders(PLATFORM)} else
                   {of_objects} if lane["command"] in code_versions._object_folders(PLATFORM) else
                   code_versions.arm_modules(PLATFORM, build) if build else code_versions.entry(PLATFORM, lane))
        files = set().union(*(code_versions._with_children(PLATFORM, crate, path) for crate, path in modules))
        found[name] = any(decides(each) for each in files)
    return found


class TheRule(unittest.TestCase):
    LANES = collect_lane.contract()["collect"]["lanes"]

    def test_a_lane_started_by_its_inputs_rebuilds_under_the_version_its_assets_moved_to(self):
        load = next(lane for lane in self.LANES.values() if collect_lane.started_by_inputs(lane))
        collector = next(lane for lane in self.LANES.values() if not collect_lane.started_by_inputs(lane))
        self.assertEqual(code_change.environment(load, [("v2", "v1"), ("v2", "v2")]), {code_change.REBUILD_ENV: "v2"})
        self.assertEqual(code_change.environment(load, [("v2", "v2")]), {}, "settled under it")
        self.assertEqual(code_change.environment(load, [("v2", None)]), {}, "never settled")
        self.assertEqual(code_change.environment(load, [(None, "v1")]), {}, "no code version")
        self.assertEqual(code_change.environment(collector, [("v2", "v1")]), {}, "a collector's code starts nothing")
        self.assertEqual(code_change.held(load, False, [("v2", "v1")]), "v2")
        self.assertIsNone(code_change.held(load, True, [("v2", "v1")]), "the owner's approval runs it")
        self.assertIsNone(code_change.held(collector, False, [("v2", "v1")]))
        self.assertEqual(code_change.held(load, False, [("v2", None)]), "v2", "a first build waits too")
        self.assertIsNone(code_change.held(load, True, [("v2", None)]))

    def test_the_photos_backup_waits_for_no_approval_and_settles_under_its_new_code(self):
        copy = self.LANES["customer_photo_copy"]
        self.assertTrue(collect_lane.started_by_inputs(copy))
        self.assertIsNone(code_change.held(copy, False, [("v2", "v1")]))
        extra = code_change.environment(copy, [("v2", "v1")])
        self.assertEqual(extra, {})
        self.assertEqual(code_change.outcome("unchanged", extra), "unchanged", "nothing new to copy is no rebuild owed")

    def test_the_lane_that_puts_an_edition_in_service_waits_for_no_approval(self):
        switch = self.LANES["serving_edition_switch"]
        self.assertTrue(collect_lane.started_by_inputs(switch))
        for before in ("v1", None):
            self.assertIsNone(code_change.held(switch, False, [("v2", before)]), before)
            self.assertEqual(code_change.environment(switch, [("v2", before)]), {}, before)

    def test_the_owner_approves_a_run_by_its_tag_or_the_contract_by_the_version_it_moved_to(self):
        platform = {"checks": {"code_changed": {"approved": {"lane_a": {"version": "v2", "approved": "owner 01-02"}}}}}
        tag = {collect_lane.APPROVED_TAG: " by hand "}
        self.assertEqual(code_change.approval(platform, "lane_a", {}, [("v2", "v1")]), "owner 01-02")
        self.assertEqual(code_change.approval(platform, "lane_a", {}, [("v3", "v1")]), "", "a later change: nobody's")
        self.assertEqual(code_change.approval(platform, "lane_a", {}, [("v1", "v1")]), "", "nothing moved")
        self.assertEqual(code_change.approval(platform, "lane_b", {}, [("v2", "v1")]), "")
        self.assertEqual(code_change.approval(platform, "lane_b", tag, [("v2", "v1")]), "by hand")
        self.assertEqual(code_change.approval({"checks": {"code_changed": {}}}, "lane_a", {}, [("v2", "v1")]), "")

    def test_every_approval_in_the_contract_names_a_lane_a_version_and_why(self):
        approved = collect_lane.contract()["checks"]["code_changed"].get("approved", {})
        for job_id, entry in approved.items():
            self.assertIn(job_id, self.LANES)
            self.assertTrue(collect_lane.started_by_inputs(self.LANES[job_id]), f"{job_id}: only a load is held")
            self.assertEqual(set(entry), {"version", "approved", "max_cost_usd"}, job_id)
            self.assertTrue(entry["version"].strip() and entry["approved"].strip(), job_id)
            seconds = collect_lane.run_seconds(collect_lane.contract(), job_id, entry["max_cost_usd"])
            self.assertGreater(seconds, 60, job_id)

    def test_an_approved_rebuild_s_cost_is_each_run_s_ceiling_on_time(self):
        platform = collect_lane.contract()
        job_id = next(name for name, lane in sorted(self.LANES.items())
                      if collect_lane.started_by_inputs(lane) and "size" in lane)

        def tags(approved):
            # Whatever the contract itself approves now.
            rule = {**platform["checks"]["code_changed"], "approved": approved}
            under = {**platform, "checks": {**platform["checks"], "code_changed": rule}}
            return collect_lane.run_tags(under, job_id, self.LANES[job_id])

        self.assertNotIn("dagster/max_runtime", tags({}))
        self.assertEqual(tags({job_id: {"version": "v2", "approved": "owner", "max_cost_usd": 1.0}})["dagster/max_runtime"],
                         str(collect_lane.run_seconds(platform, job_id, 1.0)))

    def test_a_command_that_wrote_nothing_under_a_rebuild_did_not_rebuild(self):
        rebuild = {code_change.REBUILD_ENV: "v2"}
        self.assertEqual(code_change.outcome("unchanged", rebuild), code_change.NOT_REBUILT)
        self.assertEqual(code_change.outcome("skipped", rebuild), code_change.NOT_REBUILT)
        self.assertEqual(code_change.outcome(collect_lane.MATERIALIZES, rebuild), collect_lane.MATERIALIZES)
        self.assertEqual(code_change.outcome(collect_lane.WAITING, rebuild), collect_lane.WAITING)
        self.assertEqual(code_change.outcome("unchanged", {}), "unchanged")
        self.assertEqual(code_change.outcome("unchanged", rebuild, {code_change.REBUILT_UNDER: "v2"}), "unchanged",
                         "it read the version, which owed nothing to write")
        self.assertEqual(code_change.outcome("unchanged", rebuild, {code_change.REBUILT_UNDER: "v1"}),
                         code_change.NOT_REBUILT, "another version")
        waits = {code_change.WAITS_FOR_EXPORT: "20990101"}
        self.assertEqual(code_change.outcome(collect_lane.MATERIALIZES, rebuild, waits), code_change.NOT_REBUILT,
                         "it committed what was exported and left an edition")
        self.assertEqual(code_change.outcome(collect_lane.MATERIALIZES, {}, waits), collect_lane.MATERIALIZES, "a day's wait")
        effective = {**rebuild, collect_lane.CODE_VERSION_ENV: "built-under"}
        self.assertEqual(code_change.outcome("unchanged", effective), "unchanged", "told its tables' own version")

    def test_dagster_and_the_publisher_name_one_setting(self):
        part = (PLATFORM / PART).read_text(encoding="utf-8")
        short = code_change.REBUILD_ENV.removeprefix("FOUNDATION_PLATFORM_")
        self.assertIn(f"pub const REBUILD_ENV: &str = foundation_shared_kernel::settings::names::{short};", part)
        self.assertIn(f'pub const REBUILT_UNDER: &str = "{code_change.REBUILT_UNDER}";', part)
        naming = json.loads((PLATFORM / "config" / "environment-variable-naming.contract.json").read_text(encoding="utf-8"))
        self.assertIn(code_change.REBUILD_ENV, json.dumps(naming))

    def test_every_lane_started_by_its_inputs_decides_with_the_shared_part_but_the_listed_ones(self):
        found = adopts(self.LANES)
        pending = collections.Counter(self.LANES[name]["command"] for name, adopted in found.items() if not adopted)
        self.assertEqual(dict(pending), {command: count for command, (count, _) in OTHERWISE.items()})
        self.assertTrue(found["rt_molit_real_transaction_silver"], "a Silver load by the shared plan")


if __name__ == "__main__":
    unittest.main()
