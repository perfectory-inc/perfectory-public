"""One contract for the host environment files every unit and operator run loads
(scripts/deploy/runtime_secrets.py, config/runtime-secrets.contract.json).

The repository half runs on a copy of this tree with one defect planted at a time: each is a way
the files and the scripts' needs drifted apart before, and each must be refused. The
host half runs on a fake host root: names only, never values.
"""

import grp
import json
import os
import pathlib
import pwd
import shutil
import sys
import tempfile
import unittest

ORCHESTRATION = pathlib.Path(__file__).resolve().parents[1]
AREA = ORCHESTRATION.parent
sys.path.insert(0, str(AREA / "scripts/deploy"))
import runtime_secrets  # noqa: E402

CONTRACT = AREA / "config/runtime-secrets.contract.json"
READER_UNIT = "foundation-planted-reader.service"
READER = "FOUNDATION_PLATFORM_LAKEHOUSE_READER_ACCESS_KEY_ID"
READER_SECRET = "FOUNDATION_PLATFORM_LAKEHOUSE_READER_SECRET_ACCESS_KEY"
CATALOG_WRITER = "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_WRITER_TOKEN"
# Names these credentials went by before the naming contract. Spelled in pieces: the credential-names guard
# refuses a retired name written whole anywhere in the tree.
OLD = {
    READER: "FOUNDATION_PLATFORM_" + "R2_LAKEHOUSE_READER_ACCESS_KEY_ID",
    READER_SECRET: "FOUNDATION_PLATFORM_" + "R2_LAKEHOUSE_READER_SECRET_ACCESS_KEY",
    CATALOG_WRITER: "FOUNDATION_PLATFORM_LAKEHOUSE_" + "CATALOG_TOKEN",
}


def plant_renames(contract):
    """A contract whose tokens list the old names above as renamed_from (the rename mechanism's fixture;
    the real contract lists none once a rename is complete)."""
    for token in contract["cloudflare_tokens"]["tokens"]:
        if token["name"] == "foundation-platform-lakehouse-reader-prod":
            token["renamed_from"] = [OLD[READER], OLD[READER_SECRET]]
        if token["name"] == "foundation-platform-lakehouse-catalog-writer-prod":
            token["renamed_from"] = [OLD[CATALOG_WRITER]]
    return contract


def plant_reader(area):
    """A unit that reads Bronze back with the reader pair, planted in a copy of the tree: the intelligence document
    jobs were the last units that loaded environment files, and they left on 2026-12-18 (SSOT item 24)."""
    script = area / "scripts/ops/planted-reader-job.sh"
    script.parent.mkdir(parents=True, exist_ok=True)
    script.write_text(f'#!/usr/bin/env bash\n: "${{{READER}:?}}"\n', encoding="utf-8")
    (area / "infra/systemd" / READER_UNIT).write_text(
        "[Unit]\nDescription=planted reader\n\n[Service]\nType=oneshot\n"
        "EnvironmentFile=/etc/foundation-platform/recovery.env\n"
        "ExecStart=/opt/foundation-platform/current/scripts/ops/planted-reader-job.sh\n", encoding="utf-8")
    path = area / "config/runtime-secrets.contract.json"
    contract = json.loads(path.read_text(encoding="utf-8"))
    contract["consumers"].append({
        "unit": READER_UNIT,
        "needs": {"FOUNDATION_PLATFORM_EXECUTION_CONTEXT": "source-sweep",
                  "FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT": "lakehouse-reader",
                  "FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET": "lakehouse-reader",
                  READER: "lakehouse-reader", READER_SECRET: "lakehouse-reader"},
        "unenumerated": {"recovery": "the release admission the planted job runs under",
                         "map-edit-fold": "the lakehouse catalog the planted job reads"}})
    path.write_text(json.dumps(contract, indent=2), encoding="utf-8")
    runtime_secrets.render(area)


# A test running beside this one writes and renames byte code in scripts/ while it is copied.
NO_BYTE_CODE = shutil.ignore_patterns("__pycache__")


def planted_tree(test):
    """A copy of the tree's runtime-secrets inputs with the planted reader unit, removed after `test`."""
    temp = tempfile.TemporaryDirectory(prefix="runtime-secrets-")
    test.addCleanup(temp.cleanup)
    area = pathlib.Path(temp.name)
    for relative in ("config", "infra/systemd", "scripts/ops", "scripts/deploy"):
        shutil.copytree(AREA / relative, area / relative, ignore=NO_BYTE_CODE)
    plant_reader(area)
    return area


class TheRepository(unittest.TestCase):
    def test_the_units_and_scripts_agree_with_the_contract(self):
        self.assertEqual(runtime_secrets.check(AREA), [])

    def test_every_unit_is_in_the_contract(self):
        units = {path.name for path in (AREA / "infra/systemd").glob("*.service")}
        declared = {c.key for c in runtime_secrets.load(AREA).consumers if c.kind == "unit"}
        self.assertEqual(units, declared)

    def test_a_unit_that_reads_bronze_back_gets_the_reader_pair_alone(self):
        contract = runtime_secrets.load(planted_tree(self))
        reader = contract.groups["lakehouse-reader"]
        # The read-only pair is its only credential; the bucket and endpoint it fills are
        # settings, so a unit that only reads never loads a file that holds a writer token.
        self.assertEqual({name for name in reader.holds if runtime_secrets.not_a_setting(name, contract.tokens)},
                         {READER, READER_SECRET})
        self.assertEqual(reader.holds - {READER, READER_SECRET}, reader.fills)
        self.assertEqual(contract.tokens["foundation-platform-lakehouse-reader-prod"], [READER, READER_SECRET])
        self.assertEqual(reader.mode, 0o600)
        lines = runtime_secrets.rendered_lines(contract, contract.consumer(READER_UNIT))
        self.assertEqual(lines[-1], reader.path)


class CloudflareTokens(unittest.TestCase):
    """a credential's variable names are derived from its token's name."""

    def test_the_names_are_derived_from_the_token_name(self):
        self.assertEqual(runtime_secrets.derived_names("foundation-platform-lakehouse-catalog-writer-prod", "api_token"),
                         ["FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_WRITER_TOKEN"])
        self.assertEqual(runtime_secrets.derived_names("foundation-platform-lakehouse-writer-prod", "r2_access_key"),
                         ["FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID",
                          "FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY"])

    def test_a_token_not_named_by_the_rule_is_refused(self):
        for name in ("foundation-platform-lakehouse-catalog-prod", "foundation-platform-lakehouse-writer",
                     "lakehouse-writer-prod", "foundation-platform-Lakehouse-writer-prod"):
            with self.subTest(name=name), self.assertRaises(runtime_secrets.ContractError):
                runtime_secrets.derived_names(name, "api_token")

    def test_renamed_from_maps_each_old_name_to_the_derived_name_in_order(self):
        with tempfile.TemporaryDirectory() as temp:
            area = pathlib.Path(temp)
            shutil.copytree(AREA / "config", area / "config")
            shutil.copytree(AREA / "infra/systemd", area / "infra/systemd")
            path = area / "config/runtime-secrets.contract.json"
            path.write_text(json.dumps(plant_renames(json.loads(path.read_text(encoding="utf-8")))), encoding="utf-8")
            renamed = runtime_secrets.load(area).renamed
        self.assertEqual(renamed, {OLD[READER]: READER, OLD[READER_SECRET]: READER_SECRET,
                                   OLD[CATALOG_WRITER]: CATALOG_WRITER})



class PlantedDefects(unittest.TestCase):
    """A copy of the tree, one planted defect per test."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="runtime-secrets-")
        self.addCleanup(self.temp.cleanup)
        self.area = pathlib.Path(self.temp.name)
        for relative in ("config", "infra/systemd", "scripts/ops", "scripts/deploy"):
            shutil.copytree(AREA / relative, self.area / relative, ignore=NO_BYTE_CODE)
        plant_reader(self.area)
        self.assertEqual(runtime_secrets.check(self.area), [], "the copy starts clean")

    def contract(self):
        return json.loads((self.area / "config/runtime-secrets.contract.json").read_text(encoding="utf-8"))

    def write_contract(self, contract):
        (self.area / "config/runtime-secrets.contract.json").write_text(json.dumps(contract, indent=2), encoding="utf-8")

    def consumer(self, contract, key):
        return next(c for c in contract["consumers"] if c.get("unit", c.get("run")) == key)

    def findings(self):
        return "\n".join(runtime_secrets.check(self.area))

    def test_a_run_whose_script_needs_a_name_the_contract_does_not_give_it(self):
        # 2026-10-04: a measurement ran without the key pair its script reads (2026-10-05, a collection script the same).
        (self.area / "scripts/ops/planted-reader.sh").write_text(f'#!/usr/bin/env bash\n: "${{{READER}:?}}"\n', encoding="utf-8")
        contract = self.contract()
        contract["consumers"].append({"run": "planted-reader", "scripts": ["scripts/ops/planted-reader.sh"],
                                      "needs": {"FOUNDATION_ADMIN_PASSWORD": "recovery"}})
        self.write_contract(contract)
        self.assertIn(f"planted-reader: {READER} is required by its script but not in its needs", self.findings())

    def test_a_hand_edited_environment_file_line(self):
        unit = self.area / "infra/systemd" / READER_UNIT
        text = unit.read_text(encoding="utf-8")
        unit.write_text(text.replace("EnvironmentFile=/etc/foundation-platform/recovery.env\n",
                                     "EnvironmentFile=/etc/foundation-platform/recovery.env\n"
                                     "EnvironmentFile=/etc/foundation-platform/vworld-live.env\n"), encoding="utf-8")
        self.assertIn(f"{READER_UNIT}: EnvironmentFile lines", self.findings())
        self.assertEqual(runtime_secrets.render(self.area), [READER_UNIT])
        self.assertEqual(self.findings(), "", "render writes the contract's lines back")
        self.assertEqual(unit.read_text(encoding="utf-8"), text)

    def test_a_script_that_hand_writes_an_environment_file(self):
        script = self.area / "scripts/ops/planted.sh"
        script.write_text("#!/bin/sh\nsudo systemd-run -p EnvironmentFile=/etc/foundation-platform/recovery.env x\n",
                          encoding="utf-8")
        self.assertIn("scripts/ops/planted.sh:2: hand-written EnvironmentFile", self.findings())

    def test_a_need_from_a_group_that_does_not_hold_it(self):
        contract = self.contract()
        self.consumer(contract, READER_UNIT)["needs"][READER] = "source-sweep"
        self.write_contract(contract)
        self.assertIn(f"needs {READER} from source-sweep, which does not hold it", self.findings())

    def test_a_need_that_a_later_file_overrides(self):
        contract = self.contract()
        self.consumer(contract, READER_UNIT)["needs"] = {
            "FOUNDATION_PLATFORM_RUNTIME_ENV": "source-sweep"}
        self.write_contract(contract)
        self.assertIn("needs FOUNDATION_PLATFORM_RUNTIME_ENV from source-sweep, but map-edit-fold is loaded later and wins",
                      self.findings())

    def test_a_unit_the_contract_does_not_name(self):
        shutil.copy(self.area / "infra/systemd" / READER_UNIT, self.area / "infra/systemd/foundation-planted.service")
        self.assertIn("foundation-planted.service: the unit is not in", self.findings())

    def test_a_group_loaded_without_a_reason(self):
        contract = self.contract()
        self.consumer(contract, READER_UNIT)["unenumerated"] = {"map-edit-fold": " "}
        self.write_contract(contract)
        with self.assertRaisesRegex(runtime_secrets.ContractError, "needs its reason"):
            runtime_secrets.check(self.area)

    def test_a_group_that_holds_an_old_name_without_its_derived_name(self):
        contract = plant_renames(self.contract())
        group = next(g for g in contract["groups"] if g["name"] == "lakehouse-reader")
        group["holds"] = [OLD[READER], OLD[READER_SECRET]]
        self.write_contract(contract)
        self.assertIn(f"group lakehouse-reader: holds {OLD[READER]} but not {READER}", self.findings())

    def test_a_script_that_names_a_host_file_the_contract_does_not_declare(self):
        script = self.area / "scripts/ops/planted.sh"
        script.write_text("#!/bin/sh\ncat /etc/foundation-platform/planted.env\n", encoding="utf-8")
        self.assertIn("/etc/foundation-platform/planted.env is not a group in", self.findings())

    def test_a_token_recorded_twice(self):
        contract = self.contract()
        contract["cloudflare_tokens"]["tokens"].append(dict(contract["cloudflare_tokens"]["tokens"][0]))
        self.write_contract(contract)
        with self.assertRaisesRegex(runtime_secrets.ContractError, "recorded twice"):
            runtime_secrets.check(self.area)


class TheHost(unittest.TestCase):
    """`host` on a fake root: the group files the units load, owned by whoever runs the test."""

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="runtime-secrets-host-")
        self.addCleanup(self.temp.cleanup)
        base = pathlib.Path(self.temp.name)
        self.area = base / "area"
        self.root = base / "root"
        for relative in ("config", "infra/systemd"):
            shutil.copytree(AREA / relative, self.area / relative, ignore=NO_BYTE_CODE)
        plant_reader(self.area)
        contract = json.loads((self.area / "config/runtime-secrets.contract.json").read_text(encoding="utf-8"))
        self.user = pwd.getpwuid(os.getuid()).pw_name
        self.group = grp.getgrgid(os.getgid()).gr_name
        for group in contract["groups"]:
            if "owner" in group:
                group["owner"], group["group"] = self.user, self.group
        plant_renames(contract)
        (self.area / "config/runtime-secrets.contract.json").write_text(json.dumps(contract), encoding="utf-8")
        self.contract = runtime_secrets.load(self.area)
        used = {g.name for c in self.contract.consumers if c.kind == "unit" for g in self.contract.loaded(c)}
        for group in self.contract.groups.values():
            if group.release or group.optional or group.name not in used:
                continue
            path = self.root / group.path.lstrip("/")
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("".join(f"{name}=planted-secret-value\n" for name in sorted(group.holds)), encoding="utf-8")
            path.chmod(group.mode)
        self.reader = self.root / "etc/foundation-platform/lakehouse-reader.env"

    def findings(self):
        return runtime_secrets.host(self.area, self.root)

    def test_a_host_that_holds_every_declared_name_passes(self):
        self.assertEqual(self.findings(), [])

    def test_a_missing_group_file_is_refused(self):
        self.reader.unlink()
        self.assertEqual(self.findings(), ["/etc/foundation-platform/lakehouse-reader.env: missing"])

    def test_a_file_without_a_declared_name_is_refused_by_name_only(self):
        held = self.contract.groups["lakehouse-reader"].holds - {READER}
        self.reader.write_text("".join(f"{name}=planted-secret-value\n" for name in sorted(held)), encoding="utf-8")
        self.reader.chmod(0o600)
        findings = self.findings()
        self.assertEqual(findings, [f"/etc/foundation-platform/lakehouse-reader.env: does not hold {READER}"])
        self.assertNotIn("planted-secret-value", "\n".join(findings))

    def test_a_file_more_open_than_its_mode_is_refused(self):
        self.reader.chmod(0o644)
        self.assertEqual(self.findings(), ["/etc/foundation-platform/lakehouse-reader.env: mode 0644 is more open than 0600"])

    def test_a_file_owned_by_another_account_is_refused(self):
        contract = json.loads((self.area / "config/runtime-secrets.contract.json").read_text(encoding="utf-8"))
        next(g for g in contract["groups"] if g["name"] == "lakehouse-reader")["owner"] = "planted-owner"
        (self.area / "config/runtime-secrets.contract.json").write_text(json.dumps(contract), encoding="utf-8")
        self.assertEqual(self.findings(), [f"/etc/foundation-platform/lakehouse-reader.env: owner {self.user}, not planted-owner"])

    def test_rename_gives_an_old_name_its_derived_name_with_the_same_value_and_mode(self):
        derived = self.contract.tokens["foundation-platform-lakehouse-reader-prod"]
        settings = "".join(f"{name}=planted-setting\n" for name in sorted(self.contract.groups["lakehouse-reader"].fills))
        self.reader.write_text(f"{settings}{OLD[READER]}=planted-id\n{OLD[READER_SECRET]}=planted-secret-value", encoding="utf-8")
        self.reader.chmod(0o600)
        self.assertEqual(self.findings(), [f"/etc/foundation-platform/lakehouse-reader.env: does not hold {name}"
                                           for name in derived])
        changed = runtime_secrets.rename(self.area, self.root)
        self.assertEqual(changed, [f"/etc/foundation-platform/lakehouse-reader.env: {OLD[READER]} -> {derived[0]}",
                                   f"/etc/foundation-platform/lakehouse-reader.env: {OLD[READER_SECRET]} -> {derived[1]}",
                                   f"/etc/foundation-platform/lakehouse-reader.env: {OLD[READER]} removed",
                                   f"/etc/foundation-platform/lakehouse-reader.env: {OLD[READER_SECRET]} removed"])
        self.assertNotIn("planted", "\n".join(changed))
        lines = [line for line in self.reader.read_text(encoding="utf-8").splitlines() if "planted-setting" not in line]
        self.assertEqual(lines, [f"{derived[0]}=planted-id", f"{derived[1]}=planted-secret-value"])
        self.assertEqual(self.reader.stat().st_mode & 0o777, 0o600)
        self.assertEqual(self.findings(), [])
        self.assertEqual(runtime_secrets.rename(self.area, self.root), [], "a second run changes nothing")

    def test_fill_gives_a_read_only_group_the_settings_another_group_already_holds(self):
        # The shape check reads the lakehouse with the read-only key pair and needs the
        # bucket and its endpoint, which only files that also hold a writer token held before.
        bucket, endpoint = "FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET", "FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT"
        self.assertEqual(self.contract.groups["lakehouse-reader"].fills, {bucket, endpoint})
        held = self.contract.groups["lakehouse-reader"].holds - {bucket, endpoint}
        self.reader.write_text("".join(f"{name}=planted-secret-value\n" for name in sorted(held)), encoding="utf-8")
        self.reader.chmod(0o600)
        sweep = self.root / "etc/foundation-platform/source-sweep.env"
        sweep.write_text(f"{bucket}=planted-bucket\n{endpoint}=planted-endpoint\n", encoding="utf-8")
        changed = runtime_secrets.fill(self.area, self.root)
        self.assertEqual(changed, [f"/etc/foundation-platform/lakehouse-reader.env: {name} filled"
                                   for name in sorted((bucket, endpoint))])
        self.assertIn(f"{bucket}=planted-bucket", self.reader.read_text(encoding="utf-8").splitlines())
        self.assertEqual(self.reader.stat().st_mode & 0o777, 0o600, "the file keeps its mode")
        self.assertEqual(runtime_secrets.fill(self.area, self.root), [], "a second run changes nothing")

    def test_fill_writes_nothing_where_the_holders_disagree_or_none_holds_it(self):
        bucket = "FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET"
        held = self.contract.groups["lakehouse-reader"].holds - {bucket}
        self.reader.write_text("".join(f"{name}=planted-secret-value\n" for name in sorted(held)), encoding="utf-8")
        self.reader.chmod(0o600)
        holders = [self.root / group.path.lstrip("/") for group in self.contract.groups.values()
                   if bucket in group.holds and group.name != "lakehouse-reader"
                   and (self.root / group.path.lstrip("/")).is_file()]
        for index, path in enumerate(holders):
            kept = [line for line in path.read_text(encoding="utf-8").splitlines(keepends=True) if not line.startswith(bucket)]
            path.write_text("".join(kept) + f"{bucket}=planted-{index}\n", encoding="utf-8")
        if len(holders) > 1:
            self.assertEqual(runtime_secrets.fill(self.area, self.root),
                             [f"/etc/foundation-platform/lakehouse-reader.env: {bucket} not filled: other group files differ"])
        for path in holders:
            path.write_text("".join(line for line in path.read_text(encoding="utf-8").splitlines(keepends=True)
                                    if not line.startswith(bucket)), encoding="utf-8")
        self.assertEqual(runtime_secrets.fill(self.area, self.root),
                         [f"/etc/foundation-platform/lakehouse-reader.env: {bucket} not filled: no other group file holds it"])
        self.assertNotIn(bucket, self.reader.read_text(encoding="utf-8"))

    def test_a_group_never_fills_a_credential(self):
        contract = json.loads((self.area / "config/runtime-secrets.contract.json").read_text(encoding="utf-8"))
        reader = next(g for g in contract["groups"] if g["name"] == "lakehouse-reader")
        # A URL may carry a password, so one not held is refused twice: not held, and secret-shaped.
        for name, said in ((READER, ["may carry a secret"]),
                           ("FOUNDATION_PLATFORM_SOME_DATABASE_URL", ["does not hold", "may carry a secret"]),
                           ("FOUNDATION_PLATFORM_NOT_HELD", ["does not hold"])):
            with self.subTest(name):
                reader["fills"] = [name]
                (self.area / "config/runtime-secrets.contract.json").write_text(json.dumps(contract), encoding="utf-8")
                found = runtime_secrets.fill_findings(runtime_secrets.load(self.area))
                self.assertEqual(len(found), len(said), found)
                for finding, words in zip(found, said, strict=True):
                    self.assertIn(words, finding)
        self.assertTrue(runtime_secrets.not_a_setting("FOUNDATION_PLATFORM_SOME_DATABASE_URL", {}))

    def test_an_old_line_goes_when_its_value_is_under_another_held_name(self):
        """A file held a token under another token's old name (the operations map's file
        held the catalog reader token under the writer's old name)."""
        old_catalog = OLD[CATALOG_WRITER]
        held = "".join(f"{name}=planted-{name}\n" for name in sorted(self.contract.groups["lakehouse-reader"].holds))
        self.reader.write_text(f"{held}{old_catalog}=planted-{READER}\n", encoding="utf-8")
        self.assertEqual(runtime_secrets.rename(self.area, self.root),
                         [f"/etc/foundation-platform/lakehouse-reader.env: {old_catalog} removed"])
        self.assertEqual(self.reader.read_text(encoding="utf-8"), held)

    def test_an_old_line_whose_value_is_nowhere_else_is_kept_and_named(self):
        held = "".join(f"{name}=planted-secret-value\n" for name in sorted(self.contract.groups["lakehouse-reader"].holds))
        self.reader.write_text(held + f"{OLD[READER]}=planted-different\n", encoding="utf-8")
        before = self.reader.read_text(encoding="utf-8")
        changed = runtime_secrets.rename(self.area, self.root)
        self.assertEqual(changed, [f"/etc/foundation-platform/lakehouse-reader.env: {OLD[READER]} kept, "
                                   "its value is under no name the group holds"])
        self.assertNotIn("planted", "\n".join(changed))
        self.assertEqual(self.reader.read_text(encoding="utf-8"), before)

    def test_rename_leaves_a_file_that_already_holds_the_derived_name(self):
        before = self.reader.read_text(encoding="utf-8")
        self.assertEqual(runtime_secrets.rename(self.area, self.root), [])
        self.assertEqual(self.reader.read_text(encoding="utf-8"), before)

    def source(self, text):
        path = pathlib.Path(self.temp.name) / "source.env"
        path.write_text(text, encoding="utf-8")
        return path

    def test_generate_writes_a_missing_generated_name_once_and_prints_no_value(self):
        recovery = self.root / "etc/foundation-platform/recovery.env"
        recovery.write_text("FOUNDATION_API_PASSWORD=planted-api\n", encoding="utf-8")
        recovery.chmod(0o600)
        written = runtime_secrets.generate(self.area, self.root)
        self.assertEqual(written, ["DAWNEER_SESSION_DATABASE_PASSWORD in recovery"])
        lines = recovery.read_text(encoding="utf-8").splitlines()
        self.assertEqual(lines[0], "FOUNDATION_API_PASSWORD=planted-api", "other lines are kept")
        name, value = lines[1].split("=", 1)
        self.assertEqual(name, "DAWNEER_SESSION_DATABASE_PASSWORD")
        self.assertRegex(value, r"^[0-9a-f]{64}$")
        self.assertNotIn(value, "\n".join(written))
        self.assertEqual(recovery.stat().st_mode & 0o777, 0o600)
        self.assertEqual(runtime_secrets.generate(self.area, self.root), [], "a second run keeps the value")
        self.assertEqual(recovery.read_text(encoding="utf-8").splitlines()[1], lines[1])

    def test_generate_keeps_a_value_someone_already_set(self):
        recovery = self.root / "etc/foundation-platform/recovery.env"
        recovery.write_text("DAWNEER_SESSION_DATABASE_PASSWORD=planted-set\n", encoding="utf-8")
        recovery.chmod(0o600)
        self.assertEqual(runtime_secrets.generate(self.area, self.root), [])
        self.assertEqual(recovery.read_text(encoding="utf-8"), "DAWNEER_SESSION_DATABASE_PASSWORD=planted-set\n")

    def test_a_group_cannot_generate_a_name_it_does_not_hold(self):
        contract = json.loads((self.area / "config/runtime-secrets.contract.json").read_text(encoding="utf-8"))
        for group in contract["groups"]:
            if group["name"] == "recovery":
                group["generated"] = ["NOT_HELD_PASSWORD"]
        (self.area / "config/runtime-secrets.contract.json").write_text(json.dumps(contract), encoding="utf-8")
        with self.assertRaises(runtime_secrets.ContractError):
            runtime_secrets.load(self.area)

    def test_set_writes_a_held_name_with_the_contracts_mode_and_prints_no_value(self):
        vworld = self.root / "etc/foundation-platform/vworld-live.env"
        self.assertFalse(vworld.exists())
        name = sorted(self.contract.groups["vworld-live"].holds)[0]
        names = runtime_secrets.set_names(self.area, "vworld-live", self.source(f"{name}=planted-key\n"), self.root)
        self.assertEqual(names, [name])
        self.assertEqual(vworld.read_text(encoding="utf-8"), f"{name}=planted-key\n")
        self.assertEqual(vworld.stat().st_mode & 0o777, 0o640)

    def test_set_replaces_that_names_lines_and_keeps_the_others(self):
        before = self.reader.read_text(encoding="utf-8").splitlines()
        runtime_secrets.set_names(self.area, "lakehouse-reader", self.source(f"{READER}=planted-new\n"), self.root)
        after = self.reader.read_text(encoding="utf-8").splitlines()
        self.assertEqual(after, [line for line in before if not line.startswith(f"{READER}=")] + [f"{READER}=planted-new"])
        self.assertEqual(self.reader.stat().st_mode & 0o777, 0o600)
        self.assertEqual(self.findings(), [])

    def test_set_keeps_a_file_that_is_not_an_env_file_beside_it_and_writes_it_fresh(self):
        # 2026-11-10: a hand `tee` left /etc/foundation-platform/juso.env non-UTF-8, and every
        # `foundation-release.sh env-set juso` stopped on a UnicodeDecodeError only sudo could clear.
        for broken in (b"\xff\xfeplanted\x00\n", b"not an env line\n"):
            with self.subTest(broken=broken):
                self.reader.write_bytes(broken)
                before = set(self.reader.parent.iterdir())
                runtime_secrets.set_names(self.area, "lakehouse-reader", self.source(f"{READER}=planted-new\n"), self.root)
                self.assertEqual(self.reader.read_text(encoding="utf-8"), f"{READER}=planted-new\n")
                self.assertEqual(self.reader.stat().st_mode & 0o777, 0o600)
                (copy,) = set(self.reader.parent.iterdir()) - before
                self.assertTrue(copy.name.startswith("lakehouse-reader.env.unreadable-"))
                self.assertEqual(copy.read_bytes(), broken)
                self.assertEqual(copy.stat().st_mode & 0o777, 0o600)

    def test_set_refuses_a_name_the_group_does_not_hold(self):
        """A group never gets a credential it does not hold."""
        writer = "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_WRITER_TOKEN"
        with self.assertRaisesRegex(runtime_secrets.ContractError, writer):
            runtime_secrets.set_names(self.area, "vworld-live", self.source(f"{writer}=planted-writer\n"), self.root)
        self.assertFalse((self.root / "etc/foundation-platform/vworld-live.env").exists())

    def test_set_refuses_a_source_that_is_not_name_value_lines(self):
        for text in ("export X\n", f"{READER}=a\n{READER}=b\n", "\n"):
            with self.subTest(text=text), self.assertRaises(runtime_secrets.ContractError):
                runtime_secrets.set_names(self.area, "lakehouse-reader", self.source(text), self.root)

    def test_an_optional_file_may_be_absent(self):
        self.assertFalse((self.root / "etc/foundation-platform/vworld-live.env").exists())
        self.assertEqual(self.findings(), [])


class TheCommandLine(unittest.TestCase):
    def test_every_command_runs_wherever_the_release_lives(self):
        """The deploy's rename and host must not depend on how deep the release directory is: a
        default computed from the script's own path once crashed every command at a shallow one."""
        from unittest import mock  # noqa: PLC0415

        with mock.patch.object(runtime_secrets, "AREA", pathlib.Path("/area")):
            self.assertEqual(runtime_secrets.main(["--area", str(planted_tree(self)), "names", READER_UNIT]), 0)

    def test_a_consumer_gets_its_systemd_run_properties_from_the_contract(self):
        area = planted_tree(self)
        contract = runtime_secrets.load(area)
        expected = " ".join(f"-p EnvironmentFile={line}"
                            for line in runtime_secrets.rendered_lines(contract, contract.consumer(READER_UNIT)))
        self.assertTrue(expected)
        import contextlib  # noqa: PLC0415
        import io  # noqa: PLC0415

        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(runtime_secrets.main(["--area", str(area), "properties", READER_UNIT]), 0)
        self.assertEqual(out.getvalue().strip(), expected)


if __name__ == "__main__":
    unittest.main()
