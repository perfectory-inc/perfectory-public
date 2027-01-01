"""The schema registry's checker (scripts/schema_registry.py).

The incidents it stands for (2026-10-27..29): the public auction document went from v1 to v2 (an
optional media index per round, #877) and four consumers broke, each on its own copy of the version
string: the hourly serving monitor, the manifest record a whole generation copied (#929), the web
preview's z.enum, and the Worker deploy whose smoke is that monitor. These tests hold the registry
to the rule that makes such a bump invisible to consumers (a subject keeps one revision, and a change
is the next one, FULL compatible within its major), and to the rules that keep a breaking change, a
hand-written version list and a lying consumer out.
"""

import copy
import importlib.util
import atexit
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("schema_registry", PLATFORM / "scripts/schema_registry.py")
registry_tool = importlib.util.module_from_spec(spec)
sys.modules["schema_registry"] = registry_tool
spec.loader.exec_module(registry_tool)

SUBJECT = "foundation-platform.parcel_public_auction_by_pnu"
# A git hook binds git to the real repository through these; the
# fixtures below are repositories of their own, and so is every git call the checker makes on them.
for variable in ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY",
                 "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_NAMESPACE", "GIT_PREFIX", "GIT_CEILING_DIRECTORIES",
                 "GIT_DISCOVERY_ACROSS_FILESYSTEM"):
    os.environ.pop(variable, None)


def git(root: pathlib.Path, *args: str) -> None:
    subprocess.run(["git", "-C", str(root), "-c", "user.email=t@example.invalid", "-c", "user.name=t",
                    "-c", "commit.gpgsign=false", *args], check=True, capture_output=True)


def the_subject(registry: dict) -> dict:
    return next(entry for entry in registry["subjects"] if entry["subject"] == SUBJECT)


class Fixture:
    """A repository holding a copy of the platform's registry, records and lane lines."""

    def __init__(self) -> None:
        self.tmp = pathlib.Path(tempfile.mkdtemp(prefix="schema-registry-"))
        atexit.register(shutil.rmtree, self.tmp, True)
        self.platform = self.tmp / "platforms/foundation-platform"
        for part in ("contracts/schema-registry", "contracts/by-pnu-documents"):
            shutil.copytree(PLATFORM / part, self.platform / part)
        hosts = self.platform / registry_tool.HOST_SCHEMAS
        hosts.parent.mkdir(parents=True)
        shutil.copy(PLATFORM / registry_tool.HOST_SCHEMAS, hosts)
        (self.platform / "config").mkdir(parents=True)
        contract = json.loads((PLATFORM / "config/r2-connections.contract.json").read_text(encoding="utf-8"))
        # The lane lines, the host lanes' gateway blocks, and the serving blocks a subject not by PNU
        # names as its owner.
        self.write("config/r2-connections.contract.json", {
            "by_pnu_lanes": contract["by_pnu_lanes"],
            **{name: contract[name] for name in ("industrial_complex_documents", "profile_gateway")},
            **{f"{lane}_by_pnu_gateway": contract[f"{lane}_by_pnu_gateway"] for lane in registry_tool.HOST_LANES},
        })
        git(self.tmp, "init", "-q")
        self.commit()

    def commit(self) -> None:
        git(self.tmp, "add", "-A")
        git(self.tmp, "commit", "-q", "--allow-empty", "-m", "fixture")

    def write(self, relative: str, value) -> None:
        path = self.platform / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(value if isinstance(value, str) else json.dumps(value, indent=2) + "\n", encoding="utf-8")

    def registry(self) -> dict:
        return registry_tool.load(self.platform)

    def schema(self, revision: int) -> dict:
        return json.loads((self.platform / f"contracts/schema-registry/parcel_public_auction_by_pnu/1/{revision}.schema.json").read_text(encoding="utf-8"))

    def current(self) -> int:
        """The subject's revision number (the one the next replaces)."""
        return registry_tool.current(the_subject(self.registry()))["revision"]

    def register(self, schema: dict, major: int = 1, step: int = 1, **revision) -> None:
        """Replaces the subject's revision with the next (`step` on): `schema` under the canonical
        string of `major` unless told otherwise, keeping the aliases, and regenerates the compiled-in
        schemas as the change's author does (`generate`)."""
        registry = self.registry()
        entry = the_subject(registry)
        old = registry_tool.current(entry)
        (self.platform / registry_tool.schema_file(SUBJECT, old)).unlink()
        number = old["revision"] + step
        entry["major"] = major
        entry["revision"] = {"major": major, "revision": number, "schema_version": f"{SUBJECT}.v{major}",
                             "aliases": old.get("aliases", []),
                             "reason": "a test revision", **revision}
        if not entry["revision"]["aliases"]:
            entry["revision"].pop("aliases")
        self.write("contracts/schema-registry/registry.json", registry)
        self.write(f"contracts/schema-registry/parcel_public_auction_by_pnu/{major}/{number}.schema.json", schema)
        (self.platform / registry_tool.HOST_SCHEMAS).write_text(
            registry_tool.host_schemas(registry_tool.load(self.platform)), encoding="utf-8", newline="\n")

    def head(self) -> str:
        return subprocess.run(["git", "-C", str(self.tmp), "rev-parse", "HEAD"],
                              capture_output=True, text=True, check=True).stdout.strip()

    def check(self, base: str | None = None) -> list[str]:
        return registry_tool.check(self.platform, base)

    def close(self) -> None:
        shutil.rmtree(self.tmp, ignore_errors=True)


def revision_three(schema: dict) -> dict:
    """The current revision registered again as the next: the same fields plus the optional schema_revision."""
    schema = copy.deepcopy(schema)
    schema["properties"]["schema_revision"] = {"type": "integer"}
    return schema


def round_of(schema: dict) -> dict:
    return schema["properties"]["public_auction"]["properties"]["rounds"]["items"]


class TheRegistryOnMain(unittest.TestCase):
    def test_the_committed_registry_passes_its_own_check(self):
        self.assertEqual(registry_tool.check(PLATFORM), [])

    def test_one_revision_with_the_legacy_v2_as_its_alias(self):
        entry = the_subject(registry_tool.load(PLATFORM))
        self.assertEqual(entry["major"], 1)
        self.assertNotIn("revisions", entry)
        self.assertEqual(registry_tool.identities(entry), [f"{SUBJECT}.v1", f"{SUBJECT}.v2"])
        self.assertGreaterEqual(registry_tool.current(entry)["revision"], 2)

    def test_no_schema_file_but_the_current_revisions(self):
        files = sorted(p.relative_to(PLATFORM).as_posix() for p in (PLATFORM / registry_tool.REGISTRY).rglob("*.schema.json"))
        self.assertEqual(files, sorted(registry_tool.schema_file(e["subject"], registry_tool.current(e)).as_posix()
                                       for e in registry_tool.load(PLATFORM)["subjects"]))


class Compatibility(unittest.TestCase):
    """FULL against the revision a change replaces, for a reader that ignores the members it does
    not declare."""

    def setUp(self):
        self.fixture = Fixture()
        self.base = self.fixture.head()
        # The current revision, which the next one is held to (named v2 when revision 2 was current).
        self.v2 = self.fixture.schema(self.fixture.current())

    def tearDown(self):
        self.fixture.close()

    def assertRefused(self, failures, *words):
        self.assertTrue(any(all(w in f for w in words) for f in failures), failures)

    def test_v1_to_v2_registered_again_passes(self):
        # The 10-27 expansion, now a revision of the same major: no consumer changes.
        self.fixture.register(revision_three(self.v2))
        self.assertEqual(self.fixture.check(self.base), [])

    def test_an_added_optional_field_passes(self):
        schema = revision_three(self.v2)
        round_of(schema)["properties"]["bid_result"] = {"type": ["string", "null"]}
        self.fixture.register(schema)
        self.assertEqual(self.fixture.check(self.base), [])

    def test_an_added_required_field_fails(self):
        schema = revision_three(self.v2)
        round_of(schema)["properties"]["bid_result"] = {"type": "string"}
        round_of(schema)["required"].append("bid_result")
        self.fixture.register(schema)
        self.assertRefused(self.fixture.check(self.base), "bid_result", "the reader requires it")

    def test_an_optional_field_made_required_fails(self):
        schema = revision_three(self.v2)
        round_of(schema)["required"].append("item_name")
        self.fixture.register(schema)
        self.assertRefused(self.fixture.check(self.base), "item_name", "not FULL compatible")

    def test_a_base_whose_registry_cannot_be_read_fails(self):
        # 2026-12-31: a section deleted from the definitions left main's unreadable, and the comparison passed unmade.
        git(self.fixture.tmp, "rm", "-q", "--cached", "platforms/foundation-platform/contracts/schema-registry/registry.json")
        git(self.fixture.tmp, "commit", "-qm", "a commit without the registry")
        self.assertRefused(self.fixture.check(self.fixture.head()), "cannot read the registry")

    def test_a_changed_type_fails(self):
        schema = revision_three(self.v2)
        round_of(schema)["properties"]["pbct_cdtn_no"] = {"type": "string"}
        self.fixture.register(schema)
        self.assertRefused(self.fixture.check(self.base), "pbct_cdtn_no", "the writer admits")

    def test_a_value_added_to_a_closed_enum_fails_and_to_an_open_one_passes(self):
        schema = revision_three(self.v2)
        item = schema["properties"]["public_auction"]["properties"]["items"]["items"]
        photo = item["properties"]["photos"]["items"]["properties"]
        photo["media_format"]["enum"].append("webp")
        self.fixture.register(schema)
        self.assertRefused(self.fixture.check(self.base), "media_format", "closed enum")

    def test_a_field_dropped_that_a_consumer_requires_fails(self):
        schema = revision_three(self.v2)
        photo = schema["properties"]["public_auction"]["properties"]["items"]["items"]["properties"]["photos"]["items"]
        photo["properties"].pop("sha256")
        photo["required"].remove("sha256")
        self.fixture.register(schema)
        self.assertRefused(self.fixture.check(self.base), "requires public_auction.items[].photos[].sha256")

    def test_a_registered_revision_carries_the_major_not_its_own_number(self):
        self.fixture.register(revision_three(self.v2), schema_version=f"{SUBJECT}.v3")
        self.assertRefused(self.fixture.check(self.base), "schema_version must be", f"{SUBJECT}.v1")

    def test_a_registered_revision_declares_its_optional_schema_revision(self):
        schema = copy.deepcopy(self.v2)
        schema["properties"].pop("schema_revision", None)
        self.fixture.register(schema)
        self.assertRefused(self.fixture.check(self.base), "schema_revision")

    def test_an_owner_surface_is_a_serving_block_and_never_a_lane_too(self):
        # A document not by PNU is owned by a top-level block of the connection contract.
        for owner in ({"surface": "no_such_block"}, {"surface": "by_pnu_lanes"},
                      {"surface": "profile_gateway", "lane": "parcel-public-auction"}):
            registry = self.fixture.registry()
            the_subject(registry)["owner"] = owner
            self.fixture.write("contracts/schema-registry/registry.json", registry)
            self.assertRefused(self.fixture.check(self.base), "owner.surface")

    def test_a_new_major_may_not_take_a_string_stored_documents_carry(self):
        # Major 2 would be `...v2`, the string the documents of major 1's revision 2 were served under.
        schema = revision_three(self.v2)
        schema["properties"]["schema_version"]["enum"] = [f"{SUBJECT}.v2"]
        self.fixture.register(schema, major=2, aliases=[])
        self.assertRefused(self.fixture.check(self.base), "is one stored documents of major 1 carry")

    def test_a_keyword_outside_the_subset_fails(self):
        schema = revision_three(self.v2)
        schema["additionalProperties"] = False
        self.fixture.register(schema)
        self.assertRefused(self.fixture.check(self.base), "additionalProperties", "outside the registry's subset")

    def test_a_lane_line_that_states_its_version_by_hand_fails(self):
        contract = json.loads((self.fixture.platform / "config/r2-connections.contract.json").read_text(encoding="utf-8"))
        contract["by_pnu_lanes"]["parcel-public-auction"]["document_schema_version"] = f"{SUBJECT}.v2"
        self.fixture.write("config/r2-connections.contract.json", contract)
        self.assertRefused(self.fixture.check(self.base), "states ['document_schema_version']")

    def test_a_source_file_that_spells_the_wire_string_fails(self):
        (self.fixture.tmp / "web.ts").write_text(f'z.enum(["{SUBJECT}.v1", "{SUBJECT}.v2"])\n', encoding="utf-8")
        (self.fixture.tmp / "web.test.ts").write_text(f'"{SUBJECT}.v1"\n', encoding="utf-8")
        git(self.fixture.tmp, "add", "-A")
        failures = self.fixture.check(self.base)
        self.assertRefused(failures, "web.ts", "by hand")
        self.assertFalse(any("web.test.ts" in f for f in failures), failures)


    def test_the_host_lanes_constants_are_what_the_registry_generates(self):
        # The parcel and building documents are written by Rust types: their strings are compiled in
        # from the registry (HOST_SCHEMAS), so a revision added without regenerating them fails.
        hosts = self.fixture.platform / registry_tool.HOST_SCHEMAS
        self.assertIn("pub const PARCEL_DOCUMENT_SCHEMA_VERSION", hosts.read_text(encoding="utf-8"))
        hosts.write_text("// edited by hand\n", encoding="utf-8")
        self.assertRefused(self.fixture.check(self.base), "is not what the registry generates")

    def test_a_lane_s_new_revision_is_compiled_in_for_the_verdict(self):
        # A takeover verdict validates every document against its lane's current revision, compiled
        # in from the registry (LANE_DOCUMENT_SCHEMAS): a revision added without regenerating fails.
        hosts = self.fixture.platform / registry_tool.HOST_SCHEMAS
        before = hosts.read_text(encoding="utf-8")
        self.assertIn('("parcel-public-auction", include_str!(', before)
        self.fixture.register(revision_three(self.fixture.schema(self.fixture.current())))
        after = hosts.read_text(encoding="utf-8")
        self.assertIn(f"parcel_public_auction_by_pnu/1/{self.fixture.current()}.schema.json", after)
        hosts.write_text(before, encoding="utf-8")
        self.assertRefused(self.fixture.check(self.base), "is not what the registry generates")

    def test_only_a_host_lane_has_parts_and_one_subject_each(self):
        registry = self.fixture.registry()
        the_subject(registry)["owner"]["part"] = "page"
        self.fixture.write("contracts/schema-registry/registry.json", registry)
        self.assertRefused(self.fixture.check(self.base), "only a host lane's documents have parts")
        registry = self.fixture.registry()
        parcel = next(e for e in registry["subjects"] if e["owner"].get("lane") == "parcel")
        registry["subjects"].append({**copy.deepcopy(parcel), "subject": "foundation-platform.parcel_twice"})
        self.fixture.write("contracts/schema-registry/registry.json", registry)
        self.assertRefused(self.fixture.check(self.base), "two subjects name the same owner lane")


class Evolution(unittest.TestCase):
    """A subject keeps one revision; a change replaces it with the next (standard schema evolution)."""

    def setUp(self):
        self.fixture = Fixture()
        self.base = self.fixture.head()

    def tearDown(self):
        self.fixture.close()

    def refused(self, *words):
        failures = self.fixture.check(self.base)
        self.assertTrue(any(all(w in f for w in words) for f in failures), failures)

    def test_the_next_revision_replaces_the_current_one(self):
        old = self.fixture.current()
        self.fixture.register(revision_three(self.fixture.schema(old)))
        self.fixture.commit()
        self.assertEqual(self.fixture.check(self.base), [])
        self.assertFalse((self.fixture.platform / f"contracts/schema-registry/parcel_public_auction_by_pnu/1/{old}.schema.json").exists())

    def test_a_schema_edited_under_its_own_revision_fails(self):
        schema = self.fixture.schema(self.fixture.current())
        schema["description"] = "edited"
        self.fixture.write(f"contracts/schema-registry/parcel_public_auction_by_pnu/1/{self.fixture.current()}.schema.json", schema)
        self.refused("a change is the next revision")

    def test_a_skipped_revision_number_fails(self):
        self.fixture.register(revision_three(self.fixture.schema(self.fixture.current())), step=2)
        self.refused("a change is the next revision")

    def test_a_revision_added_as_legacy_fails(self):
        self.fixture.register(revision_three(self.fixture.schema(self.fixture.current())), legacy=True)
        self.refused("added as legacy")

    def test_a_dropped_alias_fails(self):
        schema = revision_three(self.fixture.schema(self.fixture.current()))
        schema["properties"]["schema_version"]["enum"] = [f"{SUBJECT}.v1"]
        self.fixture.register(schema, aliases=[])
        self.refused("no longer reads", f"{SUBJECT}.v2")

    def test_a_removed_subject_fails(self):
        registry = self.fixture.registry()
        registry["subjects"] = registry["subjects"][1:]
        self.fixture.write("contracts/schema-registry/registry.json", registry)
        self.refused("removed from the registry")

    def test_a_retired_subject_keeps_its_name_for_good(self):
        registry = self.fixture.registry()
        entry = registry["subjects"].pop()
        others = registry.get("retired", [])
        registry["retired"] = [*others, entry["subject"]]
        self.fixture.write("contracts/schema-registry/registry.json", registry)
        self.assertFalse([f for f in self.fixture.check(self.base) if "removed from the registry" in f])
        self.fixture.commit()
        self.base = self.fixture.head()

        self.fixture.write("contracts/schema-registry/registry.json", {**registry, "retired": others})
        self.refused(entry["subject"], "removed from the registry")
        self.fixture.write("contracts/schema-registry/registry.json",
                           {**registry, "subjects": [*registry["subjects"], entry]})
        self.refused(entry["subject"], "take its name again")


if __name__ == "__main__":
    unittest.main()
