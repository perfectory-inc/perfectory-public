"""scripts/ci/lakekeeper-canary.py, the Lakekeeper upgrade canary on a CI runner (root ADR-0633).

The canary is worth something only while it runs what prod runs, so its settings are held to the stack's own
(infra/aws-lakekeeper): the catalog's and OpenFGA's environment names, the probes' environment, the images (the
version contract's, through the canary contract), the bootstrap SQL it reuses; the mock issuer mints the claims the
catalog's required-claim rules admit; every step names a principal the run has; a run's warehouse is its own prefix of
the dev bucket, the one the job removes; and no secret goes on a command line.
"""

import importlib.util
import json
import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[4]
PLATFORM = ROOT / "platforms" / "foundation-platform"
STACK = PLATFORM / "infra" / "aws-lakekeeper"
SCRIPT = ROOT / "scripts" / "ci" / "lakekeeper-canary.py"


def load():
    spec = importlib.util.spec_from_file_location("lakekeeper_canary", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def block(text: str, start: str) -> str:
    """The text of the `start = {` block up to its closing brace at the same indent."""
    begin = text.index(start)
    indent = text[:begin].rsplit("\n", 1)[1]
    end = text.index(f"\n{indent}}}", begin)
    return text[begin:end]


class ItRunsWhatProdRuns(unittest.TestCase):
    def setUp(self) -> None:
        self.module = load()
        self.contract = self.module.contract()
        self.secrets = self.module.run_secrets(self.contract)

    def test_the_catalog_gets_every_setting_and_secret_the_stack_gives_it(self) -> None:
        text = (STACK / "catalog.tf").read_text(encoding="utf-8")
        wanted = set(re.findall(r"\b(LAKEKEEPER__[A-Z0-9_]+|RUST_LOG)\b", block(text, "catalog_settings = {")))
        wanted |= set(re.findall(r'name = "(LAKEKEEPER__[A-Z0-9_]+)"', block(text, "catalog_secrets = [")))
        self.assertEqual(set(self.module.catalog_settings(self.contract, self.secrets)), wanted)

    def test_openfga_gets_every_setting_the_stack_gives_it(self) -> None:
        text = (STACK / "authz.tf").read_text(encoding="utf-8")
        wanted = set(re.findall(r'name = "(OPENFGA_[A-Z0-9_]+)"', text))
        self.assertEqual(set(self.module.authz_settings(self.contract, self.secrets)), wanted)

    def test_a_probe_gets_the_stack_s_probe_environment(self) -> None:
        text = (STACK / "probes.tf").read_text(encoding="utf-8")
        shared = set(re.findall(r"^\s+([A-Z_]+)\s+=", block(text, "probe_environment = {"), re.MULTILINE)) - {"PROBE_COMMON"}
        per_principal = {"PRINCIPAL", "DECLARED", "CLIENT_ID", "CLIENT_SECRET"}
        self.assertEqual(set(self.module.probe_environment(self.contract, self.secrets, "1-1", "lane-a")), shared | per_principal)

    def test_the_images_are_the_stack_s_pins(self) -> None:
        images = self.contract["images"]
        stack = "\n".join(path.read_text(encoding="utf-8") for path in STACK.glob("*.tf"))
        for role in ("authz", "catalog", "probe"):
            self.assertIn(images[role].split("@")[1], stack, role)
        versions = json.loads((ROOT / "tools" / "technology-versions.contract.json").read_text(encoding="utf-8"))["container_images"]
        for role in ("postgres", "authz", "catalog", "issuer", "probe"):
            reference, digest = images[role].split("@")
            name = reference.removeprefix("public.ecr.aws/docker/library/")
            self.assertEqual(versions.get(reference, versions.get(name)), digest, role)

    def test_the_databases_come_from_the_stack_s_bootstrap(self) -> None:
        source = SCRIPT.read_text(encoding="utf-8")
        self.assertIn('STACK / "database-bootstrap.sql"', source)
        sql = (STACK / "database-bootstrap.sql").read_text(encoding="utf-8")
        for name in ("CATALOG_USER", "CATALOG_DB", "CATALOG_LIMIT", "CATALOG_PASSWORD", "AUTHZ_USER", "AUTHZ_DB", "AUTHZ_LIMIT", "AUTHZ_PASSWORD"):
            self.assertIn(f"\\getenv", sql)
            self.assertIn(name, sql)
            self.assertIn(f'"{name}"', source)


class TheIssuerAndTheSteps(unittest.TestCase):
    def setUp(self) -> None:
        self.module = load()
        self.contract = self.module.contract()

    def test_the_mock_mints_the_claims_the_catalog_admits(self) -> None:
        settings = self.module.catalog_settings(self.contract, self.module.run_secrets(self.contract))
        [callback] = self.module.issuer_config(self.contract)["tokenCallbacks"]
        claims = callback["requestMappings"][0]["claims"]
        self.assertEqual(claims["token_use"], "access")
        self.assertEqual(settings["LAKEKEEPER__OPENID_REQUIRED_CLAIMS__TOKENUSE__ANY_OF"], f"[{claims['token_use']}]")
        self.assertEqual((claims["sub"], claims["client_id"]), ("${clientId}", "${clientId}"))
        self.assertEqual(settings["LAKEKEEPER__OPENID_SUBJECT_CLAIM"], "sub")
        self.assertEqual(callback["issuerId"], self.contract["identity"]["issuer_id"])
        self.assertTrue(settings["LAKEKEEPER__OPENID_PROVIDER_URI"].endswith(f"/{callback['issuerId']}"))
        declared = [name for name, principal in self.contract["identity"]["principals"].items() if principal["declared"]]
        self.assertEqual(settings["LAKEKEEPER__OPENID_REQUIRED_CLAIMS__CLIENT__ANY_OF"], f"[{', '.join(sorted(declared))}]")
        self.assertNotIn("outsider", settings["LAKEKEEPER__OPENID_REQUIRED_CLAIMS__CLIENT__ANY_OF"])

    def test_every_step_names_a_principal_of_the_run(self) -> None:
        principals = set(self.contract["identity"]["principals"]) | {"rust", "logscan"}
        for step in self.contract["upgrade_canary"]["steps"]:
            self.assertIn(step["run"][0], principals, step)

    def test_a_run_s_warehouse_is_its_own_prefix_of_the_dev_bucket(self) -> None:
        warehouse = self.module.warehouse(self.contract, "123-1")
        self.assertEqual(warehouse["key_prefix"], "canary/123-1/tables")
        self.assertEqual(warehouse["bucket"], "foundation-platform-lakehouse-dev")
        declaration = self.module.declaration(self.contract, "123-1")
        self.assertEqual(declaration["warehouse"], warehouse)
        self.assertEqual(declaration["operator"], f"oidc~{self.contract['identity']['operator']}")
        self.assertNotIn("prod", warehouse["bucket"])

    def test_the_log_scan_looks_for_every_secret_of_the_run(self) -> None:
        secrets = self.module.run_secrets(self.contract)
        values = set(self.module.secret_values(secrets).values())
        self.assertLessEqual({secrets["catalog_db"], secrets["authz_db"], secrets["encryption_key"], secrets["authz_key"],
                              *secrets["clients"].values()}, values)
        self.assertTrue(all(len(value) >= 8 for value in values))

    def test_the_retired_rig_s_purge_is_its_own_dev_prefix_only(self) -> None:
        bucket, prefix = self.module.retired_prefix()
        dev = json.loads((PLATFORM / "config" / "lakekeeper-dev.contract.json").read_text(encoding="utf-8"))["warehouse"]
        self.assertEqual((bucket, prefix), (dev["bucket"], dev["key_prefix"]))
        self.assertNotIn("prod", bucket)
        self.assertNotEqual(prefix, "")
        self.assertNotIn("canary", prefix)

    def test_no_value_goes_on_a_docker_command_line(self) -> None:
        arguments = self.module.env_args({"A_SECRET": "hunter2-hunter2", "B": "x"})
        self.assertEqual(arguments, ["-e", "A_SECRET", "-e", "B"])
        self.assertNotIn("hunter2-hunter2", " ".join(arguments))


if __name__ == "__main__":
    unittest.main()
