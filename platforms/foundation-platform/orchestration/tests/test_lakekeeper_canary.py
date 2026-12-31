"""scripts/ci/lakekeeper-canary.py, the Lakekeeper upgrade canary on a CI runner.

The canary is worth something only while it runs what prod runs, so its settings are held to the stack's own
(infra/aws-lakekeeper): the catalog's and OpenFGA's environment names, the probes' environment, the images (the
version contract's, through the canary contract), the bootstrap SQL it reuses; the mock issuer mints the claims the
catalog's required-claim rules admit; every step names a principal the run has; a run's warehouse is its own prefix of
the dev bucket, the one the job removes; and no secret goes on a command line.
"""

import importlib.util
import json
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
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
        for role in ("authz", "catalog"):
            self.assertIn(images[role].split("@")[1], stack, role)
        versions = json.loads((ROOT / "tools" / "technology-versions.contract.json").read_text(encoding="utf-8"))["container_images"]
        for role in ("postgres", "authz", "catalog", "issuer", "probe"):
            reference, digest = images[role].split("@")
            name = reference.removeprefix("public.ecr.aws/docker/library/")
            self.assertEqual(versions.get(reference, versions.get(name)), digest, role)

    def test_the_databases_come_from_the_stack_s_bootstrap(self) -> None:
        source = SCRIPT.read_text(encoding="utf-8")
        self.assertIn('STACK / "database-bootstrap.sql"', source)
        self.assertIn('STACK.parent / "aws-base" / "role-password.sql"', source)
        self.assertTrue((STACK.parent / "aws-base" / "role-password.sql").is_file())
        sql = (STACK / "database-bootstrap.sql").read_text(encoding="utf-8")
        for name in ("CATALOG_USER", "CATALOG_DB", "CATALOG_LIMIT", "CATALOG_PASSWORD", "AUTHZ_USER", "AUTHZ_DB", "AUTHZ_LIMIT", "AUTHZ_PASSWORD"):
            self.assertIn("\\getenv", sql)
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
        ids = sorted(self.module.client_id(name) for name in declared)
        self.assertEqual(settings["LAKEKEEPER__OPENID_REQUIRED_CLAIMS__CLIENT__ANY_OF"], f"[{', '.join(ids)}]")
        self.assertNotIn("outsider", settings["LAKEKEEPER__OPENID_REQUIRED_CLAIMS__CLIENT__ANY_OF"])

    def test_a_client_id_and_secret_are_letters_and_digits_like_cognito_s(self) -> None:
        # T9 puts both into DuckDB's CREATE SECRET text and refuses anything else (2026-12-02 run 46815912407: lane-a).
        secrets = self.module.run_secrets(self.contract)
        names = list(self.contract["identity"]["principals"])
        ids = [self.module.client_id(name) for name in names]
        self.assertEqual(len(set(ids)), len(ids))
        for name in names:
            values = self.module.probe_environment(self.contract, secrets, "123-1", name)
            self.assertTrue(values["CLIENT_ID"].isalnum() and values["CLIENT_SECRET"].isalnum(), name)
            self.assertEqual(json.loads(values["PRINCIPALS"])[name], values["CLIENT_ID"])
        lanes = self.module.declaration(self.contract, "123-1")["lanes"]
        self.assertEqual(set(lanes), {f"oidc~{self.module.client_id(lane)}" for lane in self.contract["reconciler"]["lanes"]})

    def test_down_removes_the_canary_prefix_with_a_short_key_to_that_prefix_alone(self) -> None:
        import base64
        import os
        import tempfile
        from unittest import mock
        with tempfile.TemporaryDirectory() as work:
            env = {self.module.WORK_ENV: work, self.module.R2_ENV: "account:key:parent-secret:token"}
            (pathlib.Path(work) / "state.json").write_text(json.dumps({"names": self.module.names("9-1"), "secrets": {}}), encoding="utf-8")
            with mock.patch.dict(os.environ, env), mock.patch.object(self.module, "secret_values", lambda s: {}), \
                    mock.patch.object(self.module.subprocess, "run", return_value=mock.Mock(returncode=0)) as run:
                self.assertEqual(self.module.down(), 0)
        command, held = run.call_args.args[0], run.call_args.kwargs["env"]
        bucket = self.contract["warehouse"]["bucket"]
        self.assertIn(f"s3://{bucket}/canary/", command)
        claims = base64.b64decode(held["AWS_SESSION_TOKEN"]).split(b".")[1]
        claims = json.loads(base64.urlsafe_b64decode(claims + b"=" * (-len(claims) % 4)))
        self.assertEqual((claims["bucket"], claims["scope"], claims["paths"]["prefixPaths"], claims["exp"] - claims["iat"]),
                         (bucket, "object-read-write", ["canary/"], 900))
        self.assertNotEqual(held["AWS_SECRET_ACCESS_KEY"], "parent-secret")

    def test_the_r2_commands_run_with_no_aws_profile_and_remove_every_canary_prefix(self) -> None:
        # 2026-12-02 run 46815912407: AWS_PROFILE="" is a profile named "" to the CLI, and the run's prefix stayed.
        import os
        from unittest import mock
        with mock.patch.dict(os.environ, {"AWS_PROFILE": "x", "AWS_SESSION_TOKEN": "t", "AWS_DEFAULT_PROFILE": "y"}):
            env = self.module.r2_environment({"access_key_id": "key", "secret_access_key": "secret", "session_token": "s"})
        self.assertFalse({"AWS_PROFILE", "AWS_DEFAULT_PROFILE"} & set(env))
        self.assertEqual([env[f"AWS_{name}"] for name in ("ACCESS_KEY_ID", "SECRET_ACCESS_KEY", "SESSION_TOKEN")],
                         ["key", "secret", "s"])
        self.assertEqual(self.module.canary_root(self.contract), "canary")
        self.assertTrue(self.module.warehouse(self.contract, "9-1")["key_prefix"].startswith("canary/"))

    def test_every_step_names_a_principal_of_the_run(self) -> None:
        principals = set(self.contract["identity"]["principals"]) | {"rust", "logscan"}
        for step in self.contract["upgrade_canary"]["steps"]:
            self.assertIn(step["run"][0], principals, step)

    def test_a_step_that_goes_wrong_says_why_by_its_own_judgement_alone(self) -> None:
        with tempfile.TemporaryDirectory() as made:
            probe = pathlib.Path(made, "probe.sh")
            probe.write_text("""echo 'a raw line'
echo '{"actual": 503, "check": "health", "health": {"services": {}}, "ok": false}'
echo '{"check": "another", "ok": true}'
[ "$2" != health ]
""", encoding="utf-8", newline="\n")
            ran = subprocess.run([shutil.which("bash"), (STACK / "canary.sh").as_posix()], capture_output=True, text=True, encoding="utf-8",
                                 env={**os.environ, "PROBE_RUNNER": f"bash {probe.as_posix()}"}, check=False)
        self.assertNotEqual(ran.returncode, 0)
        self.assertGreater(ran.stdout.count('"verdict": "WRONG"'), 0, ran.stderr)
        self.assertEqual(ran.stdout.count('"actual": 503'), ran.stdout.count('"verdict": "WRONG"'), ran.stdout)
        self.assertNotIn("a raw line", ran.stdout)
        self.assertNotIn('"check": "another"', ran.stdout)

    def test_a_probe_that_never_judged_says_its_exit(self) -> None:
        with tempfile.TemporaryDirectory() as made:
            probe = pathlib.Path(made, "probe.sh")
            probe.write_text("echo 'a raw line'\nexit 125\n", encoding="utf-8", newline="\n")
            ran = subprocess.run([shutil.which("bash"), (STACK / "canary.sh").as_posix()], capture_output=True, text=True, encoding="utf-8",
                                 env={**os.environ, "PROBE_RUNNER": f"bash {probe.as_posix()}"}, check=False)
        self.assertNotEqual(ran.returncode, 0)
        self.assertIn('{"judgement": "none", "exit": 125}', ran.stdout, ran.stderr)
        self.assertNotIn("a raw line", ran.stdout)

    def test_no_container_fetches_its_own_image(self) -> None:
        text = SCRIPT.read_text(encoding="utf-8")
        starts = re.findall(r'"run", ([A-Z_"-]+)', text)
        self.assertGreater(len(starts), 5)
        self.assertEqual(set(starts), {"NO_PULL"})
        self.assertIn("docker-pull.sh", text)

    def test_the_helper_fetches_every_image_the_canary_names_and_no_moving_tag(self) -> None:
        """2026-12-31: the release began to name an image by its content's hash, which the helper refused."""
        helper = (ROOT / "scripts/ci/docker-pull.sh").as_posix()
        named = [*(image for role, image in self.contract["images"].items() if role != "reason"),
                 self.module.release_images.reference("code-location")]
        with tempfile.TemporaryDirectory() as directory:
            engine = pathlib.Path(directory) / "docker"
            engine.write_text("#!/bin/sh\n[ \"$1\" = pull ] && echo \"$3\" >&2 && exit 0\nexit 1\n", encoding="utf-8", newline="\n")
            engine.chmod(0o755)

            def fetch(*images: str) -> subprocess.CompletedProcess:
                return subprocess.run([shutil.which("bash"), helper, *images], capture_output=True, text=True, check=False,
                                      env={**os.environ, "PATH": f"{directory}{os.pathsep}{os.environ['PATH']}"})

            fetched = fetch(*named)
            self.assertEqual((fetched.returncode, fetched.stderr.split()), (0, named), fetched.stderr)
            registry = named[-1].rpartition(":")[0]
            for moving in (f"{registry}:latest", registry, "postgres:17", f"postgres:{named[-1].rpartition(':')[2]}"):
                self.assertEqual(fetch(moving).returncode, 2, moving)

    def test_the_canary_inputs_name_the_reconciler_and_files_that_exist(self) -> None:
        """W126h: the canary runs only when terraform_data.canary_inputs changes, so a pattern that names nothing
        would silently drop what it should watch (the stack's precondition refuses that at plan time too)."""
        inputs = self.contract["upgrade_canary"]["inputs"]
        for pattern in inputs:
            head, _, rest = pattern.partition("{")
            choices, _, tail = rest.partition("}")
            expanded = [head + choice + tail for choice in choices.split(",")] if rest else [pattern]
            self.assertTrue(any(any(ROOT.glob(item)) for item in expanded), pattern)
        self.assertIn("platforms/foundation-platform/services/foundation-outbox-publisher/src/lakehouse_catalog_reconcile.rs", inputs)
        self.assertIn('resource "terraform_data" "canary_inputs"', (STACK / "canary-inputs.tf").read_text(encoding="utf-8"))

    def test_the_reconciler_runs_the_current_release_image_and_only_the_canary_waits_for_its_inputs(self) -> None:
        """W129 (2026-12-04): the reconciler resolves the current declaration against the contracts compiled into its
        image, so it runs the current release's image; an image held back to the last canary-input change (W128b's pin)
        refused #2021's new contract name and failed every apply. The canary alone waits for its inputs."""
        reconciler = (STACK / "reconciler.tf").read_text(encoding="utf-8")
        self.assertIn("release_image = var.code_location_image" + chr(10), reconciler)
        self.assertNotIn('resource "terraform_data" "release_image"', reconciler)
        self.assertIn('resource "terraform_data" "canary_inputs"', (STACK / "canary-inputs.tf").read_text(encoding="utf-8"))
        for name, family in (("reconciler.tf", "reconciler"), ("acceptance.tf", "acceptance")):
            text = (STACK / name).read_text(encoding="utf-8")
            definition = text[text.index(f'resource "aws_ecs_task_definition" "{family}"'):]
            definition = definition[:definition.index("\n}\n")]
            self.assertIn("image      = local.release_image", definition, name)
            self.assertNotIn("image      = var.code_location_image", definition, name)

    def test_a_run_s_warehouse_is_its_own_prefix_of_the_dev_bucket(self) -> None:
        warehouse = self.module.warehouse(self.contract, "123-1")
        self.assertEqual(warehouse["key_prefix"], "canary/123-1/tables")
        self.assertEqual(warehouse["bucket"], "foundation-platform-lakehouse-dev")
        declaration = self.module.declaration(self.contract, "123-1")
        self.assertEqual(declaration["warehouse"], warehouse)
        self.assertEqual(declaration["operator"], f"oidc~{self.module.client_id(self.contract['identity']['operator'])}")
        self.assertNotIn("prod", warehouse["bucket"])

    def test_the_log_scan_looks_for_every_secret_of_the_run(self) -> None:
        secrets = self.module.run_secrets(self.contract)
        values = set(self.module.secret_values(secrets).values())
        self.assertLessEqual({secrets["catalog_db"], secrets["authz_db"], secrets["encryption_key"], secrets["authz_key"],
                              *secrets["clients"].values()}, values)
        self.assertTrue(all(len(value) >= 8 for value in values))

    def test_no_value_goes_on_a_docker_command_line(self) -> None:
        arguments = self.module.env_args({"A_SECRET": "hunter2-hunter2", "B": "x"})
        self.assertEqual(arguments, ["-e", "A_SECRET", "-e", "B"])
        self.assertNotIn("hunter2-hunter2", " ".join(arguments))


if __name__ == "__main__":
    unittest.main()
