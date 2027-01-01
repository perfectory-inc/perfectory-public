"""Each lane's code version from the Rust it runs (orchestration/foundation_dagster/code_versions.py)."""

import json
import pathlib
import re
import subprocess
import sys
import tempfile
import textwrap
import unittest
from unittest import mock

AWS = pathlib.Path(__file__).resolve().parents[1] / "foundation_dagster"

from foundation_dagster import code_versions, collect_lane, job_code_version  # noqa: E402

PLATFORM = code_versions.PLATFORM_ROOT
LANES = code_versions.lanes(PLATFORM)


def tree(root: pathlib.Path, files: dict) -> pathlib.Path:
    for relative, text in files.items():
        path = root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(textwrap.dedent(text), encoding="utf-8")
    return root


def synthetic(root: pathlib.Path, rules="1", thing_comment="", plumbing="1", table=None, shared="crates/shared",
              table_at="table.json") -> pathlib.Path:
    """A workspace of one command (run-thing) whose module reaches a shared module that declares a version and one
    that declares none; `shared` is the shared crate's folder and `table_at` its included table's path in src."""
    return tree(root, {
        "Cargo.toml": f"""
            [workspace]
            members = ["services/foundation-outbox-publisher", "{shared}"]
            [workspace.dependencies]
            shared = {{ path = "{shared}" }}
        """,
        "services/foundation-outbox-publisher/Cargo.toml": """
            [package]
            name = "foundation-outbox-publisher"
            [dependencies]
            shared = { workspace = true }
        """,
        "services/foundation-outbox-publisher/src/main.rs": """
            mod thing;
            enum Command {
                #[command(name = "run-thing")]
                RunThing,
            }
            async fn run(command: Command) {
                let future = match command {
                    Command::RunThing => Box::pin(thing::run()),
                };
            }
        """,
        "services/foundation-outbox-publisher/src/thing.rs": f"""
            // {thing_comment}
            use shared::rules::apply;
            pub async fn run() {{ apply(); shared::plumbing::commit(); }}
        """,
        f"{shared}/Cargo.toml": '[package]\nname = "shared"\n',
        f"{shared}/src/lib.rs": "pub mod plumbing;\npub mod rules;\n",
        f"{shared}/src/rules.rs": f'pub const CODE_VERSION: &str = "{rules}";\n'
                                  f'const TABLE: &str = include_str!("{table_at}");\npub fn apply() {{}}\n',
        f"{shared}/src/{table_at}": json.dumps(table or {"column": "pnu", "reason": "why"}),
        "contracts/lakehouse/gold-panel-rebuild.contract.json": json.dumps(
            {"code_version": {"row_neutral": {"keys": {"reason": "", "$comment": ""}}}}),
        f"{shared}/src/plumbing.rs": f'pub fn commit() {{ let _ = "{plumbing}"; }}\n',
        "config/aws-platform.contract.json": json.dumps({"collect": {"lanes": {"thing": {"command": "run-thing"}}}}),
    })


class TheVersionIsTheLogicNotEveryByte(unittest.TestCase):
    LANE = {"command": "run-thing"}

    def version(self, **edits):
        with tempfile.TemporaryDirectory() as directory:
            return code_versions.rust_version(synthetic(pathlib.Path(directory), **edits), self.LANE)

    def test_the_entry_and_a_reached_declaration_move_it_and_plumbing_and_comments_do_not(self):
        base = self.version()
        self.assertRegex(base, r"^[0-9a-f]{64}$")
        self.assertNotEqual(self.version(rules="2"), base, "a raised CODE_VERSION re-runs the lane")
        self.assertEqual(self.version(thing_comment="reworded"), base, "a comment is not code")
        self.assertEqual(self.version(plumbing="2"), base, "shared code that declares nothing is plumbing")

    def test_moving_a_crate_or_an_included_file_moves_no_version(self):
        # The repository layout overhaul (coordinator 2026-12-18): a version digests contents and Rust names, not
        # folders, so a move re-runs no lane; the same move with a changed table still does.
        base = self.version()
        self.assertEqual(self.version(shared="platform/shared", table_at="contracts/table.json"), base)
        self.assertNotEqual(self.version(shared="platform/shared", table={"column": "legal_dong_code"}), base)

    def test_moving_a_lane_s_own_file_moves_no_version(self):
        from foundation_dagster import job_code_version

        def version(folder, column="pnu"):
            with tempfile.TemporaryDirectory() as directory:
                root = tree(pathlib.Path(directory), {
                    f"{folder}/rules.json": json.dumps({"column": column}),
                    "contracts/lakehouse/gold-panel-rebuild.contract.json": json.dumps({"code_version": {}})})
                return job_code_version.lane_version([f"{folder}/rules.json"], root)

        self.assertEqual(version("config"), version("datasets/silver/thing"))
        self.assertNotEqual(version("config"), version("config", "legal_dong_code"))

    def test_a_part_of_a_merged_contract_counts_as_the_file_it_was(self):
        # Merging each dataset's contracts into one file (the layout overhaul's step 3): the old file kept whole under
        # its own name, a pointer to it gives the old file's version, its row-neutral fields found by that name.
        from foundation_dagster import job_code_version

        old = {"column": "pnu", "gate": 3}
        rebuild = json.dumps({"code_version": {"row_neutral": {"fields": {"rules.json": {"gate": ""}}}}})

        def version(entry, files):
            with tempfile.TemporaryDirectory() as directory:
                root = tree(pathlib.Path(directory), {
                    **files, "contracts/lakehouse/gold-panel-rebuild.contract.json": rebuild})
                return job_code_version.lane_version([entry], root)

        alone = version("config/rules.json", {"config/rules.json": json.dumps(old)})
        merged = {"rules.json": old, "other.json": {"column": "x"}}
        at = "datasets/thing/contract.json"
        self.assertEqual(version(f"{at}#/rules.json", {at: json.dumps(merged)}), alone)
        self.assertEqual(version(f"{at}#/rules.json", {at: json.dumps({**merged, "other.json": {"column": "y"}})}),
                         alone, "another part is another lane's")
        self.assertEqual(version(f"{at}#/rules.json", {at: json.dumps({**merged, "rules.json": {**old, "gate": 4}})}),
                         alone, "a row-neutral field of the part, by its name")
        self.assertNotEqual(
            version(f"{at}#/rules.json", {at: json.dumps({**merged, "rules.json": {**old, "column": "c"}})}), alone)
        self.assertNotEqual(version(f"{at}#/missing.json", {at: json.dumps(merged)}), alone, "no such part")

    def test_what_a_column_means_moves_no_version_and_what_it_reads_does(self):
        # The rebuild contract's own rule, on a dataset folder's definition and on a JSON contract alike.
        from foundation_dagster import job_code_version

        rebuild = (PLATFORM / job_code_version.REBUILD_CONTRACT).read_text(encoding="utf-8")

        def version(name, text):
            with tempfile.TemporaryDirectory() as directory:
                root = tree(pathlib.Path(directory), {f"datasets/x/{name}": text, job_code_version.REBUILD_CONTRACT: rebuild})
                return job_code_version.lane_version([f"datasets/x/{name}"], root)

        def folder(line, rest="split: object"):
            return f"{rest}\ncolumns:\n  purpose_code: {line}\n"

        base = version("dataset.yaml", folder("{from: 29, type: string}"))
        self.assertEqual(version("dataset.yaml", "# why\n" + folder(
            "{from: 29, type: string, meaning: 주용도코드, unit: 층, codes: {1: 단독주택, 2: 공장}}")), base)
        for other in (folder("{from: 30, type: string}"), folder("{from: 29, type: string, zero: not_given}"),
                      folder("{from: 29, type: string}", "split: object\nload: {unit: row}")):
            self.assertNotEqual(version("dataset.yaml", other), base, other)
        self.assertEqual(*(version("a.json", json.dumps({"columns": {"area": {"index": 3, "meaning": meaning}}}))
                           for meaning in ("면적", "연면적(㎡)")))
        self.assertNotEqual(*(version("a.json", json.dumps({"columns": {"unit": {"index": index}}})) for index in (3, 4)))
        # And what a field of a document is called, on its line of the section's `value`.
        value = "title: 에너지\nvalue:\n  properties:\n    title: {%s}\n"
        base = version("dataset.yaml", value % "title: 쓴 양, x-unit: kWh, type: number")
        self.assertEqual(version("dataset.yaml", value % "title: 사용량, type: number"), base)
        self.assertNotEqual(version("dataset.yaml", value % "title: 쓴 양, type: string"), base)

    def test_a_range_moves_who_is_given_its_column_and_not_the_lane_that_writes_the_table(self):
        from foundation_dagster import job_code_version

        rebuild = (PLATFORM / job_code_version.REBUILD_CONTRACT).read_text(encoding="utf-8")

        def versions(most, read="columns: [area]"):
            """The version of the table's own folder, and of a section whose step reads the table."""
            with tempfile.TemporaryDirectory() as directory:
                root = tree(pathlib.Path(directory), {
                    job_code_version.REBUILD_CONTRACT: rebuild, "datasets/silver/title/dataset.yaml":
                        f"table: silver.title\ncolumns:\n  area: {{from: 1, range: [0, {most}], step: beside.sql}}\n",
                    "datasets/parcel/buildings/dataset.yaml":
                        f"title: 건물\nsteps:\n  cards:\n    reads:\n      titles: {{table: silver.title, {read}}}\n"})
                with mock.patch.object(code_versions, "_folders", return_value=["parcel/buildings"]):
                    given = code_versions._folder_files(root, {})
                return [job_code_version.lane_version(sorted(files), root)
                        for files in ({"datasets/silver/title/dataset.yaml"}, given)]

        (table, given), (table_then, given_then) = versions(100), versions(200)
        self.assertEqual(table, table_then)
        self.assertNotEqual(given, given_then)
        self.assertEqual(*(versions(most, "columns: [name], as_written: [area]")[1] for most in (100, 200)))

    def test_a_contract_it_includes_counts_without_its_row_neutral_fields(self):
        base = self.version()
        self.assertEqual(self.version(table={"column": "pnu", "reason": "reworded", "$comment": "new"}), base,
                         "a reason is not a row")
        self.assertNotEqual(self.version(table={"column": "legal_dong_code", "reason": "why"}), base)

    def test_a_section_of_a_document_has_its_own_version_and_its_lane_one_of_them_all(self):
        def versions(energy="SELECT 1", door="1"):
            with tempfile.TemporaryDirectory() as directory:
                root = tree(synthetic(pathlib.Path(directory)), {
                    "crates/publisher/foundation-publisher-silver/src/lib.rs": "pub mod dataset_stage;\n",
                    "crates/publisher/foundation-publisher-silver/src/dataset_stage.rs":
                        f'pub mod section;\npub const CODE_VERSION: &str = "{door}";\n',
                    "crates/publisher/foundation-publisher-silver/src/dataset_stage/section.rs":
                        "use super::CODE_VERSION;\npub fn rows() {}\n",
                    "datasets/x/energy/dataset.yaml": "title: 에너지\n", "datasets/x/energy/document.sql": energy,
                    "datasets/x/energy/tests/one/expect.jsonl": "{}",
                    "datasets/x/deals/dataset.yaml": "title: 실거래\n", "datasets/x/deals/document.sql": "SELECT 2",
                    "config/aws-platform.contract.json": json.dumps({"collect": {"lanes": {
                        "sync": {"command": "run-thing", "sections": "x"}}}})})
                found = code_versions.computed(root)
                record = code_versions.fixture_record(root)
                return {name: each["rust_version"] for name, each in found["lanes"].items()}, found["by_spec"], record

        base, by_spec, record = versions()
        self.assertEqual(set(base), {"sync", "sync/energy", "sync/deals"})
        self.assertEqual(set(by_spec.values()), set(base.values()), "the release image bakes each")
        self.assertEqual({name: list(each["fixtures"]) for name, each in record.items()},
                         {"sync/energy": ["datasets/x/energy/tests/one/expect.jsonl"]}, "its own cases hold its rows")

        def moved(now):
            return {name for name, version in now.items() if version != base[name]}

        self.assertEqual(moved(versions(energy="SELECT 3")[0]), {"sync", "sync/energy"})
        self.assertEqual(moved(versions(door="2")[0]), set(base), "their engine's declaration is all of theirs")

    def test_the_parts_name_what_it_digests(self):
        with tempfile.TemporaryDirectory() as directory:
            found = code_versions.parts(synthetic(pathlib.Path(directory)), self.LANE)
        self.assertEqual(found["entry"], ["crates/shared/src/table.json", "services/foundation-outbox-publisher/src/thing.rs"])
        self.assertEqual(found["declared"], {"crates/shared/src/rules.rs": "1"})

    def test_comments_go_and_strings_stay(self):
        source = 'let a = "s3://x"; // gone\nlet b = r#"-- a // b"#; /* gone */ let c = \'/\';\n/// doc\nfn x() {}'
        self.assertEqual(code_versions.code_text(source),
                         'let a = "s3://x";\nlet b = r#"-- a // b"#;  let c = \'/\';\nfn x() {}')

    def test_an_include_counts_by_its_content_not_its_path(self):
        here = 'const C: &str = include_str!("../../infra/a.json");\nconst D: &[u8] = include_bytes!(\n    "b.sql"\n);'
        moved = 'const C: &str = include_str!("../../datasets/x/a.json");\nconst D: &[u8] = include_bytes!("y/b.sql");'
        self.assertEqual(code_versions.code_text(here), code_versions.code_text(moved))
        self.assertEqual(code_versions.INCLUDED.findall(moved), ["../../datasets/x/a.json", "y/b.sql"])

    def test_a_layout_moves_no_version_and_a_string_does(self):
        wrapped = code_versions.code_text('const C: &str =\n    include_str!("a.json");\nlet s = "a  b";')
        joined = code_versions.code_text('const C: &str = include_str!(\n    "datasets/a.json"\n);\nlet s = "a  b";')
        self.assertEqual(code_versions.place_free(wrapped), code_versions.place_free(joined))
        self.assertNotEqual(code_versions.place_free('let s = "a  b";'), code_versions.place_free('let s = "a b";'))

    def test_where_a_name_of_ours_lies_moves_no_version(self):
        ours = frozenset({"outbox", "base", "catalog", "lakehouse_catalog", "lane"})
        here = code_versions.place_free(
            'use crate::lakehouse_catalog::{Settings, open};\nuse outbox::lane;\nuse std::fs;\n'
            'pub(crate) fn run() { lane::measured(open(crate::lakehouse_catalog::Settings::read(\n    "a::b",\n))) }', ours)
        moved = code_versions.place_free(
            'use base::catalog::open;\nuse base::catalog::Settings;\nuse base::measured;\nuse std::fs;\n'
            'pub fn run() { measured(open(Settings::read("a::b"))) }', ours)
        self.assertEqual(here, moved)
        for other in ('use base::catalog::{Settings, close as open};\nuse std::fs;\n'  # another item by its name
                      'pub fn run() { measured(open(Settings::read("a::b"))) }',
                      'use base::catalog::{Settings, open};\nuse tokio::fs;\n'  # another's crate
                      'pub fn run() { measured(open(Settings::read("a::b"))) }',
                      'use base::catalog::{Settings, open};\nuse std::fs;\n'  # another function
                      'pub fn run() { lane::counted(open(Settings::read("a::b"))) }'):
            with self.subTest(other):
                self.assertNotEqual(here, code_versions.place_free(other, ours))


class EveryLaneHasItsVersion(unittest.TestCase):
    def test_every_lane_resolves_to_an_entry_and_a_build_to_its_stage(self):
        stages, folders = code_versions._kind_stages(PLATFORM), code_versions._kind_folders(PLATFORM)
        self.assertTrue(folders)
        for name, lane in LANES.items():
            with self.subTest(lane=name):
                found = code_versions.parts(PLATFORM, lane)
                self.assertTrue(found["entry"], f"{name} resolves to no Rust module")
                build = lane.get("environment", {}).get(code_versions.SELECTOR)
                if build in folders:
                    # Its own folder, the functions and the source contracts it names, and nothing of another's: an edit
                    # of one builds no other again.
                    definition = (PLATFORM / "datasets" / folders[build] / "dataset.yaml").read_text(encoding="utf-8")
                    others = {path for path in found["entry"] if path.startswith("datasets/")
                              and not path.startswith(("datasets/functions/", f"datasets/{folders[build]}/"))}
                    self.assertEqual({path for path in others if not path.startswith("datasets/sources/")
                                      or path not in definition}, set())
                    self.assertIn(f"datasets/{folders[build]}/document.sql", found["entry"])
                    self.assertIn("crates/publisher/foundation-publisher-silver/src/dataset_whole.rs", found["declared"])
                elif build in stages:
                    self.assertTrue(any(path.endswith("_stage.rs") for path in found["entry"]), found["entry"])

    def test_a_lane_that_loads_folders_from_bronze_counts_each_of_its_own(self):
        loads = dict(code_versions._object_folders(PLATFORM))
        self.assertTrue(loads)
        for name, lane in LANES.items():
            if (folders := loads.pop(lane.get("command"), None)) is None:
                continue
            with self.subTest(lane=name):
                self.assertTrue(folders)
                found = code_versions.parts(PLATFORM, lane)
                self.assertEqual({path for path in found["entry"] if path.endswith("/dataset.yaml")},
                                 {f"datasets/{folder}/dataset.yaml" for folder in folders})
                self.assertFalse([path for path in found["entry"] if path.endswith(".rs")])
                # What the engine does of itself to every folder's rows.
                for module in ("dataset_object", "place_identity_stage"):
                    self.assertIn(f"crates/publisher/foundation-publisher-silver/src/{module}.rs", found["declared"])
        self.assertEqual(loads, {}, "a load no lane runs")

    def test_a_function_file_counts_for_the_folders_that_name_it_alone(self):
        folders = {path.parent.relative_to(PLATFORM / "datasets").as_posix(): path.read_text(encoding="utf-8")
                   for path in (PLATFORM / "datasets").glob("*/*/dataset.yaml")}
        lane = {"environment": {code_versions.SELECTOR: "build-synthetic"}}
        named = set()
        for folder, definition in folders.items():
            with mock.patch.object(code_versions, "_kind_folders", return_value={"build-synthetic": folder}):
                files = code_versions._folder_files(PLATFORM, lane)
            functions = {path for path in files if path.startswith("datasets/functions/")}
            self.assertEqual(bool(functions), "\nfunctions:\n" in definition, folder)
            for path in functions:
                self.assertIn(path, definition)
            named |= functions
            if folder == "parcel/buildings":
                self.assertIn("contracts/lakehouse/building-unit-handoff.json", files)
                self.assertIn("datasets/parcel/units/units.sql", files, "a step's SQL that is another folder's")
        self.assertEqual(named, {path.relative_to(PLATFORM).as_posix()
                                 for path in (PLATFORM / "datasets" / "functions").iterdir()}, "a function no folder names")

    def test_two_builds_of_different_stages_have_different_versions(self):
        self.assertNotEqual(code_versions.rust_version(PLATFORM, LANES["gold_place_id_versions_build"]),
                            code_versions.rust_version(PLATFORM, LANES["gold_parcel_marker_versions_build"]))

    def test_what_names_the_build_registry_counts_none_of_the_stages_it_lists(self):
        # A shared module names something of the crate root, the root its command list, and that list the registry of
        # every build: a raise of one document's stage marked the tiles and the loads changed too (49 lanes of 139).
        stage = "crates/publisher/foundation-publisher-silver/src/real_transaction_gold_stage.rs"
        self.assertEqual([name for name, lane in LANES.items() if stage in code_versions.parts(PLATFORM, lane)["declared"]],
                         ["gold_parcel_real_transaction_versions_build"])

    def test_the_registry_is_named_for_its_tables_and_never_to_run_a_build(self):
        # Why reach may stop at it: a module that ran a build through it would leave the build's stage uncounted.
        source = PLATFORM / code_versions.ENTRY_CRATE / "src"
        named = set()
        for path in source.rglob("*.rs"):
            relative = path.relative_to(source).as_posix()
            if relative == "main.rs" or "tests" in relative or relative.startswith("kind_versions_build"):
                continue
            for group, name in re.findall(r"\bkind_versions_build::(?:\{([^}]*)\}|(\w+))",
                                          code_versions._code(PLATFORM, path.relative_to(PLATFORM).as_posix())):
                named |= {each.strip() for each in (group or name).split(",") if each.strip()}
        self.assertLessEqual({name for name in named if not name.isupper()},
                             {"KindBuild", "declared", "named", "report", "sido_range"})

    def test_a_lane_counts_the_shared_reader_of_every_table_it_reads(self):
        # The tables are the lane's grants (the Lakekeeper declaration) but those only a check reads, which no reading of
        # the Rust makes: a raise of a shared rule must reach every lane that applies it, or that lane's old rows stay
        # served.
        readers = {
            "silver.legal_dong_code_change": {"legal_dong_code_change_stage"},
            "silver.legal_dong_code_current": {"legal_dong_code_change_stage"},
            "silver.parcel_lineage": {"parcel_lineage_stage"},
            "gold.place_id_bridge": {"place_id_join"},
            # The search names' folder reads the road addresses by its own SQL, its entry, as a section's does.
            "silver.juso_road_address": {"place_identity_stage", "search_name_index_sync", "dataset_whole", "dataset_stage"},
        }
        granted = json.loads((PLATFORM / "config/lakekeeper-declaration.v1.json").read_text(encoding="utf-8"))["lanes"]
        seen = set()
        for name in sorted(granted.keys() & LANES.keys()):
            found = code_versions.parts(PLATFORM, LANES[name])
            counted = {pathlib.PurePosixPath(path).stem for path in [*found["entry"], *found["declared"]]}
            inputs = set(granted[name].get("select", [])) - collect_lane.check_reads(name)
            for table in readers.keys() & inputs:
                seen.add(table)
                with self.subTest(lane=name, table=table):
                    self.assertTrue(readers[table] & counted)
            # And no rule for a helper beside it, whose every raise would run the lane again: the address rule reads the
            # codes in force (the file lanes share one command).
            with self.subTest(lane=name):
                if "place_identity_stage" in counted and LANES[name]["command"] != "run-data-go-kr-file-data-silver":
                    self.assertIn("silver.legal_dong_code_current", inputs)
        self.assertEqual(seen, readers.keys())

    def test_a_shared_runner_that_declares_counts_by_its_declaration(self):
        # run-silver-refresh's 34 lanes share one runner: its plumbing re-runs none of them, its raise all.
        found = code_versions.parts(PLATFORM, LANES["silver_refresh_land_use_plan"])
        runner = "crates/publisher/foundation-publisher-silver/src/remote_lakehouse_job.rs"
        self.assertIn(runner, found["declared"])
        self.assertFalse([path for path in found["entry"] if path.startswith(runner.removesuffix(".rs"))])

    def test_a_refresh_counts_its_own_source_contract_and_export_alone(self):
        refreshes = {name: lane for name, lane in LANES.items() if lane["command"] == code_versions.REFRESH}
        said = {name: code_versions.parts(PLATFORM, lane)["source"] for name, lane in refreshes.items()}
        for name, sources in said.items():
            with self.subTest(lane=name):
                self.assertEqual({each["silver_refresh"]["table"] for each in sources},
                                 set(code_versions._families(PLATFORM)) if code_versions.by_table(refreshes[name])
                                 else {sources[0]["silver_refresh"]["table"]})
        each = {name: lane for name, lane in code_versions.specs(PLATFORM).items() if lane["command"] == code_versions.REFRESH}
        self.assertGreater(len(each), len(refreshes))
        self.assertEqual(len({code_versions.rust_version(PLATFORM, lane) for lane in each.values()}), len(each))
        exports = "crates/publisher/foundation-publisher-silver/src/{}_silver_export.rs"
        for name, counted, not_counted in (("silver_refresh_land_use_plan", "land_use", "hub_register"),
                                           ("silver_refresh_building_register_master", "hub_register", "land_use")):
            with self.subTest(lane=name):
                declared = code_versions.parts(PLATFORM, LANES[name])["declared"]
                self.assertIn(exports.format(counted), declared)
                self.assertNotIn(exports.format(not_counted), declared)

    def test_a_source_contract_counts_by_what_it_says_of_the_rows(self):
        found = code_versions._refreshes(PLATFORM)
        # A land file's fields are named in its export's list, and every one of them is counted with its column.
        land = found["land-characteristic"][0]
        self.assertEqual(land["header"]["토지면적"], "area_m2")
        self.assertIsNone(land["header"]["공시지가"])
        self.assertEqual(land["types"]["area_m2"], "double")
        rule = json.loads((PLATFORM / job_code_version.REBUILD_CONTRACT).read_text(encoding="utf-8"))
        rule = rule["code_version"]["row_neutral"]

        def kept(at=0, means="a", file="b"):
            return job_code_version.without_row_neutral({
                "source": file, "columns": {"n": {"index": at, "meaning": means}}, "unused": [[1, means]], "how_measured": means,
                "handoff_prefix": file, "silver_refresh": {"lane": file, "table": "t", "compare": {"bucket_prefix_length": at}},
            }, rule, code_versions.REFRESH_SOURCE)

        self.assertEqual(kept(means="c", file="d"), kept())
        self.assertNotEqual(kept(at=2), kept())
        self.assertEqual(kept(), {"columns": {"n": {"index": 0}}, "silver_refresh": {"table": "t"}})

    def test_a_table_of_the_hub_families_says_what_a_lane_of_its_own_would(self):
        # The families' entries and a lane's own source contract say the same things in two shapes: one form of both, so
        # a table that changes its shape alone is not loaded again.
        found = code_versions._refreshes(PLATFORM)
        family, own = found["silver.building_permit_district_zone"], found["building-permit-parking"]
        self.assertEqual(family[1], own[1])
        self.assertEqual(set(family[0]) - {"row_key"}, set(own[0]))
        # How the daily files are laid on a land file's full ones is said beside its header.
        land = [said for said, _ in found.values() if "header" in said]
        self.assertEqual(["changes" in said for said in land], ["changes_source" in said["silver_refresh"] for said in land])
        self.assertTrue(all(said["changes"]["ended_when"] for said in land if "changes" in said))

    def test_no_stage_module_is_counted_by_no_lane(self):
        # A *_stage module, or one that declares a CODE_VERSION, that no lane counts would leave its old rows served
        # when it changes: a lane reaches it by a way code_versions.reach does not follow.
        self.assertEqual(code_versions.uncovered_stages(PLATFORM), [])


class AFixtureOutputMovesItsVersion(unittest.TestCase):
    """Guard: a change that moves a lane's fixture outputs (the expected rows under
    its entry modules' fixtures/ directories) and no version fails, naming the declarations to raise."""

    def test_no_lane_s_fixtures_moved_since_the_base_under_one_version(self):
        # CI gives the change's base as every selector reads it (change_scope.scope_env: a worker branch's merge base
        # with main, none for a new branch's push); here, the merge base with origin/main.
        sys.path.insert(0, str(PLATFORM.parents[1] / "scripts" / "ci"))
        import change_scope
        base = change_scope.scope_env()[1] or subprocess.run(
            ["git", "merge-base", "HEAD", "origin/main"], cwd=PLATFORM, capture_output=True, text=True,
            check=False).stdout.strip()
        if not base:
            self.skipTest("no base commit to compare with")
        now = code_versions.fixture_record(PLATFORM)
        with tempfile.TemporaryDirectory() as directory:
            then = code_versions.fixture_record(code_versions.tree_at(base, pathlib.Path(directory), PLATFORM), now)
        self.assertEqual(code_versions.fixture_verdicts(then, now, PLATFORM), [])

    def test_moved_fixtures_under_one_version_fail_and_name_the_module(self):
        lane = "gold_parcel_marker_versions_build"
        was = {lane: {"fixtures": {"t.rs": "a"}, "version": "v"}}
        verdicts = code_versions.fixture_verdicts(was, {lane: {"fixtures": {"t.rs": "b"}, "version": "v"}}, PLATFORM)
        self.assertEqual(len(verdicts), 1)
        self.assertIn("Raise CODE_VERSION", verdicts[0])
        self.assertIn("kind_versions_stage.rs", verdicts[0])
        # A raised version, or a version another change moved, passes.
        self.assertEqual(code_versions.fixture_verdicts(was, {lane: {"fixtures": {"t.rs": "b"}, "version": "w"}},
                                                        PLATFORM), [])
        self.assertEqual(code_versions.fixture_verdicts(was, {lane: {"fixtures": {"t.rs": "a"}, "version": "w"}},
                                                        PLATFORM), [])
        # A fixture file that came moves the outputs; one that went holds none and moves nothing.
        self.assertEqual(len(code_versions.fixture_verdicts(
            was, {lane: {"fixtures": {"t.rs": "a", "u.rs": "c"}, "version": "v"}}, PLATFORM)), 1)
        self.assertEqual(code_versions.fixture_verdicts(
            {lane: {"fixtures": {"t.rs": "a", "u.rs": "c"}, "version": "v"}}, was, PLATFORM), [])


    def test_only_the_expected_rows_beside_a_module_are_its_fixtures(self):
        # Coordinator 2026-12-16 (W136): test code that expects no rows moves nothing; the rows the tests expect do.
        with tempfile.TemporaryDirectory() as directory:
            root = pathlib.Path(directory)
            for each in ("src/a.rs", "src/a/tests.rs", "src/a/b_tests.rs", "src/a/fixtures/rows.json",
                         "src/a/fixtures/deep/more.csv", "src/c/mod.rs", "src/c/tests.rs", "src/c/fixtures/rows.json"):
                (root / each).parent.mkdir(parents=True, exist_ok=True)
                (root / each).write_text("x", encoding="utf-8")
            self.assertEqual(code_versions.fixtures_beside(root, {"src/a.rs", "src/c/mod.rs"}),
                             ["src/a/fixtures/deep/more.csv", "src/a/fixtures/rows.json", "src/c/fixtures/rows.json"])

    def test_lanes_of_dataset_folders_are_held_to_the_rows_of_their_own_tables(self):
        # Both auctions are loaded by one engine and expect their rows beside it: an edit of one's is no change of the other's.
        lanes = {"court_auction_silver": "court", "onbid_public_auction_silver": "onbid"}
        self.assertEqual({lane: {pathlib.PurePosixPath(each).name.split("_")[0]
                                 for each in code_versions.fixture_files(PLATFORM, LANES[lane])} for lane in lanes},
                         {lane: {source} for lane, source in lanes.items()})


class TheImageBakesTheVersions(unittest.TestCase):
    def test_a_lane_reads_its_baked_version_by_its_contract_entry(self):
        lane = LANES["gold_parcel_marker_versions_build"]
        with tempfile.TemporaryDirectory() as directory:
            baked = pathlib.Path(directory) / "code-versions.json"
            baked.write_text(json.dumps({"by_spec": {code_versions.spec_key(lane): "baked"}}), encoding="utf-8")
            code_versions._baked.cache_clear()
            try:
                with mock.patch.object(code_versions, "BAKED", baked):
                    self.assertEqual(code_versions.of(lane), "baked")
                    # The lane as Dagster reads it carries its job's started_by (collect_lane.contract, SSOT item 5):
                    # the 2026-12-16 release keyed it by that and no lane of the code location loaded.
                    self.assertEqual(code_versions.of({**lane, "started_by": "inputs"}), "baked")
                    # A lane the image did not bake (a test's) is computed where the sources are.
                    self.assertEqual(code_versions.of({**lane, "size": "other"}),
                                     code_versions.rust_version(PLATFORM, {**lane, "size": "other"}))
            finally:
                code_versions._baked.cache_clear()

    def test_every_lane_as_dagster_reads_it_finds_the_version_the_image_bakes(self):
        # The image bakes by the contract as written (code_versions.computed); Dagster asks with the lane as
        # collect_lane.contract() gives it, with its job's started_by, its command's env_prefix and its generated R2
        # prefixes (SSOT 35). 2026-12-18: the prefixes moved out of the contract and no lane of the code location loaded
        # after the deploy, which no check before it saw.
        from foundation_dagster import collect_lane

        baked = {code_versions.spec_key(lane) for lane in LANES.values()}
        for name, lane in collect_lane.contract()["collect"]["lanes"].items():
            self.assertIn(code_versions.spec_key(lane), baked, name)

    def test_the_dockerfile_bakes_it_where_code_versions_reads_it(self):
        dockerfile = (PLATFORM / "orchestration" / "deploy" / "Dockerfile.aws").read_text(encoding="utf-8")
        self.assertIn("-m foundation_dagster.code_versions --write /code-versions.json", dockerfile)
        # Every file a lane's version reads is under one of the folders the baking stage copies.
        stage = dockerfile.split(" AS code-versions", 1)[1].split("\nFROM ", 1)[0]
        sources = [line.split()[1] for line in stage.splitlines() if line.startswith("COPY ")]
        self.assertIn("orchestration/foundation_dagster", sources)
        for name, lane in LANES.items():
            found = code_versions.parts(PLATFORM, lane)
            for path in [*found["entry"], *found["declared"]]:
                self.assertTrue(any(path == source or path.startswith(source + "/") for source in sources),
                                f"{name}: the code-versions stage does not copy {path}")
        target = "/opt/foundation-platform/current/" + code_versions.BAKED.relative_to(PLATFORM).as_posix()
        self.assertIn(f"COPY --from=code-versions /code-versions.json {target}", dockerfile)


if __name__ == "__main__":
    unittest.main()
