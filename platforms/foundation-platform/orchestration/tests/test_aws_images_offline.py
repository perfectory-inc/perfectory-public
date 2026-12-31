"""Every image check of scripts/deploy/aws-images-build.py runs offline with a host name that resolves.

2026-12-02: release 092c53bf's maintenance check ran spark-submit under `docker run --network none`; the JVM asks for
the container's own name at start, which has no address without a network, and the release failed
(UnknownHostException, exit 1). Every check now takes OFFLINE: no network, and `--hostname localhost`, which every
container's /etc/hosts holds.
"""

from __future__ import annotations

import importlib.util
import io
import json
import os
import posixpath
import re
import sys
import types
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[4]
SCRIPT = ROOT / "scripts" / "deploy" / "aws-images-build.py"
RECORD_SCRIPT = ROOT / "scripts" / "deploy" / "aws-images-record.py"
CONFIG = "sha256:" + "a" * 64


def load(script: Path = SCRIPT):
    spec = importlib.util.spec_from_file_location(script.stem.replace("-", "_"), script)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class EveryImageCheckRunsOffline(unittest.TestCase):
    def setUp(self) -> None:
        self.module = load()
        self.calls = []

        def run(*args, capture=False):
            self.calls.append(args)
            return f"Loaded image ID: {CONFIG}\n" if args[:2] == ("docker", "load") else ""

        self.run = run

    def docker_runs(self):
        return [call for call in self.calls if call[:2] == ("docker", "run")]

    def assert_offline(self, call) -> None:
        self.assertIn("--network", call)
        self.assertEqual(call[call.index("--network") + 1], "none")
        self.assertIn("--hostname", call)
        self.assertEqual(call[call.index("--hostname") + 1], "localhost")

    def test_the_offline_flags_are_no_network_and_a_name_that_resolves(self) -> None:
        self.assertEqual(self.module.OFFLINE, ("--network", "none", "--hostname", "localhost"))

    def test_the_maintenance_check_runs_offline_with_a_resolvable_name(self) -> None:
        with mock.patch.object(self.module, "run", side_effect=self.run):
            self.module.maintenance_loads(Path("maintenance.oci.tar"), CONFIG)
        [check] = self.docker_runs()
        self.assert_offline(check)
        self.assertIn(self.module.MAINTENANCE_CHECK, check)

    def test_the_raon_check_runs_offline_in_the_lane_runner_s_python(self) -> None:
        with mock.patch.object(self.module, "run", side_effect=self.run), \
                mock.patch.object(self.module, "raon_agent_runs_apart") as apart:
            self.module.raon_loads(Path("raon.oci.tar"), CONFIG)
        apart.assert_called_once_with(CONFIG)
        [check] = self.docker_runs()
        self.assert_offline(check)
        lanes = json.loads((ROOT / TREE / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
        pythons = {lane["files"]["task"]["python"] for lane in lanes["collect"]["lanes"].values()
                   if "task" in lane.get("files", {})}
        self.assertEqual({check[check.index("--entrypoint") + 1]}, pythons)
        self.assertIn(self.module.RAON_CHECK, check)

    def test_the_raon_agent_runs_offline_as_the_task_definition_starts_it_and_stops_with_0(self) -> None:
        # W123o: the agent's container (files.task.agent) as its own user, under env -i, says it listens; a stop must
        # end it with 0, for Dagster Pipes fails a run whose task has any container ending otherwise.
        agent = json.loads((ROOT / TREE / "config" / "aws-platform.contract.json").read_text(
            encoding="utf-8"))["collect"]["lanes"]["vworld_dataset_sweep"]["files"]["task"]["agent"]
        for status, fails in (("0", False), ("143", True)):
            with self.subTest(status=status):
                self.calls = []

                def run(*args, capture=False, status=status):
                    self.calls.append(args)
                    return status if args[:2] == ("docker", "inspect") else ""

                done = mock.Mock(returncode=0, stdout="", stderr="")
                with mock.patch.object(self.module, "run", side_effect=run), \
                        mock.patch.object(self.module.subprocess, "run", return_value=done) as probes, \
                        redirect_stdout(io.StringIO()):
                    if fails:
                        with self.assertRaises(SystemExit):
                            self.module.raon_agent_runs_apart(CONFIG)
                    else:
                        self.module.raon_agent_runs_apart(CONFIG)
                [started] = self.docker_runs()
                self.assert_offline(started)
                self.assertEqual(started[started.index("--user") + 1], agent["user"])
                self.assertEqual(list(started[started.index(CONFIG) - 1:]),
                                 [agent["entry_point"][0], CONFIG, *agent["entry_point"][1:]])
                self.assertIn(("docker", "exec"), [tuple(call.args[0][:2]) for call in probes.call_args_list])
                self.assertIn(agent["ready_file"], probes.call_args_list[0].args[0])

    def test_the_raon_check_reads_the_contract_where_the_task_is(self) -> None:
        # W123k 2026-12-03 09:55Z: the release build failed at this check (KeyError 'BATCH_ENTRYPOINT'): it read the
        # lane's environment, where the task's is files.task.environment. It runs here on the real contract, with the
        # image's paths and the lane runner's modules stood in for.
        lanes = json.loads((ROOT / TREE / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
        [python] = {lane["files"]["task"]["python"] for lane in lanes["collect"]["lanes"].values()
                    if "task" in lane.get("files", {})}
        stubs = {"boto3": types.SimpleNamespace(__version__="stub"), "dagster_pipes": types.ModuleType("dagster_pipes")}
        with mock.patch.dict(sys.modules, stubs), mock.patch.object(sys, "executable", python),                 mock.patch.object(sys, "path", [str(ROOT / TREE / "orchestration"), *sys.path]),                 mock.patch("os.access", return_value=True) as access, mock.patch("subprocess.run"),                 redirect_stdout(io.StringIO()):
            exec(compile(self.module.RAON_CHECK, "RAON_CHECK", "exec"), {})
        self.assertIn(mock.call(lanes["collect"]["lanes"]["vworld_dataset_sweep"]["files"]["task"]["environment"]
                                ["BATCH_ENTRYPOINT"], os.X_OK), access.call_args_list)

    def test_the_code_location_and_instance_checks_run_offline(self) -> None:
        with mock.patch.object(self.module, "run", side_effect=self.run):
            self.module.loads_offline(Path("code-location.oci.tar"), CONFIG)
        runs = self.docker_runs()
        self.assertEqual(len(runs), 4)
        for call in runs:
            self.assert_offline(call)

    def test_the_migrator_check_runs_offline(self) -> None:
        refused = mock.Mock(returncode=1, stdout="", stderr="Error: Refused(\"missing required argument: --migrator-database-url <FOUNDATION_MIGRATOR_DATABASE_URL>\")")
        with mock.patch.object(self.module, "run", side_effect=self.run), \
                mock.patch.object(self.module.subprocess, "run", return_value=refused) as started:
            self.module.migrator_starts(Path("runtime.oci.tar"), CONFIG)
        self.assert_offline(tuple(started.call_args.args[0]))

    def test_each_service_image_starts_offline_and_refuses_by_the_setting_it_lacks(self) -> None:
        # W130: the console and identity images for the services that leave the data host.
        for name, (entrypoint, expected) in self.module.SERVICE_IMAGES.items():
            with self.subTest(image=name):
                refused = mock.Mock(returncode=1, stdout="", stderr=f"Error: {expected}")
                with mock.patch.object(self.module, "run", side_effect=self.run),                         mock.patch.object(self.module.subprocess, "run", return_value=refused) as started:
                    self.module.service_starts(name, Path(f"{name}.oci.tar"), CONFIG)
                call = tuple(started.call_args.args[0])
                self.assert_offline(call)
                self.assertIn(entrypoint, call)
                started_fine = mock.Mock(returncode=0, stdout="", stderr="")
                with mock.patch.object(self.module, "run", side_effect=self.run),                         mock.patch.object(self.module.subprocess, "run", return_value=started_fine),                         self.assertRaises(SystemExit):
                    self.module.service_starts(name, Path(f"{name}.oci.tar"), CONFIG)

    def test_the_identity_config_check_runs_offline_and_needs_its_module_and_opentofu(self) -> None:
        answered = mock.Mock(returncode=0, stdout="OpenTofu v1.13.11\non linux_arm64\n", stderr="")
        with mock.patch.object(self.module, "run", side_effect=self.run), \
                mock.patch.object(self.module.subprocess, "run", return_value=answered) as started:
            self.module.config_holds(Path("identity-config.oci.tar"), CONFIG)
        call = tuple(started.call_args.args[0])
        self.assert_offline(call)
        self.assertIn("test -s /work/main.tf && test -s /work/.terraform.lock.hcl && command -v sha256sum && tofu version", call)
        missing = mock.Mock(returncode=1, stdout="", stderr="")
        with mock.patch.object(self.module, "run", side_effect=self.run), \
                mock.patch.object(self.module.subprocess, "run", return_value=missing), self.assertRaises(SystemExit):
            self.module.config_holds(Path("identity-config.oci.tar"), CONFIG)

    def test_no_docker_run_names_the_network_but_through_offline(self) -> None:
        text = SCRIPT.read_text(encoding="utf-8")
        self.assertEqual(len(re.findall(r'"--network", "none"', text)), 1, "only OFFLINE names --network none")


PUBLISHER = ("publisher", "services/foundation-outbox-publisher/Dockerfile.lakehouse-control", ".", {})
RUNTIME = ("foundation-platform-runtime", "services/foundation-api/Dockerfile", ".", {})
TREE = "platforms/foundation-platform"


class ARunBuildsOnlyWhatTheChangeReaches(unittest.TestCase):
    def test_the_service_images_inputs_are_outside_the_platform_tree_and_normalized(self) -> None:
        # W130: the context of the identity runtime is platforms/identity-platform.
        _, dockerfile, context, args = self.module.identity_build()
        # Relative to the platform tree, as every build of the release is; checked as monorepo-root paths.
        self.assertEqual((posixpath.normpath(f"{TREE}/{dockerfile}"), posixpath.basename(context), args),
                         ("platforms/identity-platform/services/identity-api/Dockerfile", "identity-platform", {}))
        identity = self.module.dockerfile_inputs(dockerfile, context)
        self.assertIn("platforms/identity-platform/services/identity-api/Dockerfile", identity)
        self.assertTrue(all(".." not in path.split("/") for path in identity), identity)
        # The webs build from the repository root: their inputs are repository paths, the root's ignore file too.
        for name, (_, dockerfile, context, _) in self.module.WEB_BUILDS.items():
            with self.subTest(image=name):
                web = self.module.dockerfile_inputs(dockerfile, context)
                self.assertIn(posixpath.normpath(f"{TREE}/{dockerfile}.dockerignore"), web)
                self.assertTrue(any(path.startswith(posixpath.dirname(posixpath.normpath(f"{TREE}/{dockerfile}"))) for path in web))
                self.assertTrue(all(part not in ("..", ".") for path in web for part in path.split("/")), web)
                if name == "gongzzang-web":
                    self.assertTrue(self.module.touches({"platforms/foundation-platform/generated/openapi/member.v1.json"}, web), web)
        # The identity configuration's runner is built from its module and lock file: a change to either rebuilds it.
        _, dockerfile, context, _ = self.module.CONFIG_BUILD
        config = self.module.dockerfile_inputs(dockerfile, context)
        self.assertIn(f"{TREE}/infra/identity-zitadel/main.tf", config)
        self.assertIn(f"{TREE}/infra/identity-zitadel/.terraform.lock.hcl", config)

    """--base: an image whose inputs nothing touched since the newest release on the base's line is that release's;
    on a pull request the publisher and the runtime were 762 of the first check run's 893 seconds."""

    def setUp(self) -> None:
        self.module = load()

    def test_an_image_s_inputs_are_what_its_dockerfile_copies_and_the_build_s_definitions(self) -> None:
        publisher = self.module.dockerfile_inputs(PUBLISHER[1], PUBLISHER[2])
        for expected in (f"{TREE}/crates", f"{TREE}/Cargo.lock", f"{TREE}/services", f"{TREE}/contracts",
                         f"{TREE}/{PUBLISHER[1]}", f"{TREE}/.dockerignore", *self.module.BUILD_DEFINITIONS):
            self.assertIn(expected, publisher)
        self.assertFalse([path for path in publisher if "://" in path], "a pinned download is the Dockerfile's own")
        runtime = self.module.dockerfile_inputs(RUNTIME[1], RUNTIME[2])
        self.assertIn(f"{TREE}/migrations", runtime)
        self.assertIn(f"{TREE}/orchestration/jobs.v1.json", runtime)
        self.assertIn(f"{TREE}/contracts", runtime)

    def test_a_change_touches_an_image_by_path_by_directory_or_by_glob(self) -> None:
        runtime = self.module.dockerfile_inputs(RUNTIME[1], RUNTIME[2])
        self.assertTrue(self.module.touches({f"{TREE}/crates/x/src/lib.rs"}, runtime))
        self.assertTrue(self.module.touches({f"{TREE}/contracts/lakehouse/hub-lane-family-a.v1.json"}, runtime))
        self.assertTrue(self.module.touches({"scripts/deploy/foundation-release-admission.py"}, runtime))
        self.assertFalse(self.module.touches({f"{TREE}/orchestration/deploy/Dockerfile.maintenance"}, runtime))
        self.assertFalse(self.module.touches({f"{TREE}/orchestration/foundation_dagster/definitions.py"},
                                             self.module.dockerfile_inputs(PUBLISHER[1], PUBLISHER[2])))

    def test_the_raon_image_is_rebuilt_whenever_the_publisher_it_carries_is(self) -> None:
        # W136 2026-12-16: aws-raon builds its own amd64 publisher, so a RAON image taken from a release must carry a
        # publisher nothing changed since; the record joins that release's publisher then, never a new one with it.
        raon = self.module.raon_inputs(PUBLISHER)
        for path in self.module.dockerfile_inputs(PUBLISHER[1], PUBLISHER[2]):
            self.assertIn(path, raon)
        self.assertIn(f"{TREE}/config/provider-agent-packages.contract.json", raon)
        self.assertTrue(self.module.touches({f"{TREE}/{self.module.RAON_DOCKERFILE}"}, raon))
        self.assertTrue(self.module.touches({f"{TREE}/crates/x/src/lib.rs"}, raon))

    def inputs(self) -> dict:
        return self.module.image_inputs(PUBLISHER, RUNTIME)

    def taken(self, changed: set[str], record: dict | None) -> dict:
        with mock.patch.object(self.module, "changed_since", return_value=changed), \
                mock.patch.object(self.module, "newest_record", return_value=record), \
                mock.patch("sys.stdout"):
            return self.module.reusable("b" * 40, self.inputs(), Path("."))

    def test_only_untouched_images_come_from_the_newest_release(self) -> None:
        older = "d" * 40
        record = {"source_commit": "c" * 40, "images": {
            name: {"tag": f"t:{name}", "digest": "sha256:" + str(index) * 64}
            for index, name in enumerate(("publisher", "code-location", "maintenance", "runtime"), start=1)}}
        record["images"]["runtime"]["source_commit"] = older
        # The maintenance program, which the code location's copy of orchestration/ holds too: the publisher and the
        # runtime are the release's, each under the commit it was signed for.
        taken = self.taken({f"{TREE}/orchestration/deploy/maintenance/spark_maintenance.py"}, record)
        self.assertEqual(sorted(taken), ["publisher", "runtime"])
        self.assertEqual(taken["publisher"]["source_commit"], "c" * 40)
        self.assertEqual(taken["runtime"]["source_commit"], older)
        # A migration reaches the runtime only.
        self.assertEqual(sorted(self.taken({f"{TREE}/migrations/1_a.sql"}, record)),
                         ["code-location", "maintenance", "publisher"])
        # A crate reaches the publisher, so the code location that carries it is built again too.
        self.assertEqual(sorted(self.taken({f"{TREE}/crates/x/src/lib.rs"}, record)), ["maintenance"])
        # The extension files the code location carries, and this script, which builds every image.
        self.assertNotIn("code-location", self.taken(
            {f"{TREE}/contracts/lakehouse/duckdb-extensions.contract.json"}, record))
        self.assertEqual(self.taken({"scripts/deploy/aws-images-build.py"}, record), {})

    def test_the_matching_image_is_built_only_when_its_own_files_change(self) -> None:
        # Its Dockerfile, its lock and the training program; a crate or another image's file leaves it.
        record = {"source_commit": "c" * 40, "images": {"matching": {"tag": "t:m", "digest": "sha256:" + "5" * 64}}}
        for untouched in (f"{TREE}/crates/x/src/lib.rs", f"{TREE}/orchestration/foundation_dagster/maintenance.py",
                          f"{TREE}/orchestration/deploy/requirements-maintenance.txt"):
            self.assertEqual(sorted(self.taken({untouched}, record)), ["matching"], untouched)
        for own in ("Dockerfile.matching", "requirements-matching.txt", "matching/train_masked_lots.py"):
            self.assertEqual(self.taken({f"{TREE}/orchestration/deploy/{own}"}, record), {}, own)

    def test_with_no_base_record_or_answer_from_git_every_image_is_built(self) -> None:
        self.assertEqual(self.module.reusable(None, self.inputs(), Path(".")), {})
        self.assertEqual(self.taken(set(), None), {})
        record = {"source_commit": "c" * 40, "images": {"publisher": {"tag": "t", "digest": "sha256:" + "1" * 64}}}
        self.assertEqual(self.taken(None, record), {})

    def test_the_change_is_counted_from_the_release_taken_not_from_the_base(self) -> None:
        record = {"source_commit": "c" * 40, "images": {"publisher": {"tag": "t", "digest": "sha256:" + "1" * 64}}}
        with mock.patch.object(self.module, "changed_since", return_value=set()) as changed, \
                mock.patch.object(self.module, "newest_record", return_value=record) as newest, \
                mock.patch("sys.stdout"):
            self.module.reusable("b" * 40, self.inputs(), Path("."), verified=True)
        changed.assert_called_once_with("c" * 40)
        newest.assert_called_once_with("b" * 40, Path("."), True)

    def test_the_workflow_passes_the_pull_request_s_base(self) -> None:
        workflow = (ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        self.assertIn("BASE: ${{ github.event.pull_request.base.sha }}", workflow)
        self.assertIn('aws-images-build.py --check-only --base "$BASE"', workflow)

    def test_the_release_s_arm64_build_does_not_wait_for_the_release(self) -> None:
        """2026-12-03: aws-images needed the release job and started ~50 minutes after it; only the join waits."""
        workflow = (ROOT / ".github" / "workflows" / "foundation-release-build.yml").read_text(encoding="utf-8")
        self.assertIn("  aws-images:\n    needs: [plan]\n", workflow)
        # W136 2026-12-16: nor does the record, nor the RAON image, which builds its own amd64 publisher.
        self.assertIn("  aws-record:\n    needs: [plan, aws-images, aws-raon, release-flow]\n", workflow)
        self.assertIn("  aws-raon:\n    needs: [plan]\n", workflow)
        self.assertIn("RELEASE_PUBLISHER: ${{ needs.aws-raon.outputs.publisher }}", workflow)
        self.assertNotIn("needs.build.outputs", workflow)
        self.assertIn("aws-images-record.py --join", workflow)
        # The RAON task image is recorded only when aws-record passes it: without it the record names none and the
        # stack drops the task definition (infra/aws/task-lanes.tf).
        self.assertIn('--raon-image "$RAON_IMAGE"', workflow)
        self.assertIn("RAON_IMAGE: ${{ needs.aws-raon.outputs.raon }}", workflow)
        # A flow the branch already passed is skipped, and a skipped job skips those that need it: the record says itself
        # what it waits for, and a flow that failed here still stops it.
        self.assertIn("'release-flow') && needs.plan.outputs.passed != 'true' }}", workflow)
        self.assertIn("&& (needs.release-flow.result == 'success' || needs.plan.outputs.passed == 'true') }}", workflow)


class TheRecordJoinsWhatTheArm64BuildPushed(unittest.TestCase):
    """aws-images-record.py --join (aws-record): the release's amd64 publisher joined with the arm64 one, the record and
    its subjects. It downloads nothing, so its job restores no pinned cache (.github/actions/pinned-cache)."""

    COMMIT = "a" * 40

    def setUp(self) -> None:
        self.module = load(RECORD_SCRIPT)
        self.calls = []

    def join(self, built: dict, release_publisher: str | None,
             raon_image: str | None = None) -> tuple[dict, list[str]]:
        import json
        import tempfile

        def run(*args, capture=False):
            self.calls.append(args)
            return self.COMMIT + "\n" if args[:2] == ("git", "rev-parse") else ""

        def tag_index(reference, *sources):
            self.calls.append(("docker", "buildx", "imagetools", "create", "--tag", reference, *sources))
            return "sha256:" + "9" * 64

        with tempfile.TemporaryDirectory() as temporary:
            out = Path(temporary)
            (out / "built.json").write_text(json.dumps(built), encoding="utf-8")
            with mock.patch.object(self.module, "run", side_effect=run), \
                    mock.patch.object(self.module, "tag_index", side_effect=tag_index), \
                    mock.patch("sys.stdout"):
                self.module.join(out, "ghcr.io/o/p", release_publisher, raon_image)
            record = json.loads((out / "aws-images.json").read_text(encoding="utf-8"))
            subjects = (out / "subjects.sha256").read_text(encoding="utf-8").splitlines()
        return record, subjects

    def built(self, publisher: dict) -> dict:
        older = "d" * 40
        return {"schema_version": self.module.SCHEMA, "source_commit": self.COMMIT, "publisher": publisher,
                "measured": {},
                "images": {"code-location": {"tag": "c", "digest": "sha256:" + "2" * 64},
                           "maintenance": {"tag": "m", "digest": "sha256:" + "3" * 64, "source_commit": older},
                           "dagster": {"tag": "g", "digest": "sha256:" + "4" * 64, "source_commit": older}}}

    def test_a_built_publisher_is_joined_with_the_release_s_and_every_image_this_commit_signs_is_a_subject(self) -> None:
        arm64, amd64 = "sha256:" + "5" * 64, "sha256:" + "6" * 64
        record, subjects = self.join(self.built({"linux/arm64": arm64}), amd64)
        create = [call for call in self.calls if call[:3] == ("docker", "buildx", "imagetools")]
        self.assertEqual(create, [("docker", "buildx", "imagetools", "create", "--tag",
                                   f"ghcr.io/o/p:{self.COMMIT}-aws-publisher", f"ghcr.io/o/p@{amd64}",
                                   f"ghcr.io/o/p@{arm64}")])
        self.assertEqual(record["images"]["publisher"]["linux/amd64"], amd64)
        self.assertEqual(record["images"]["publisher"]["linux/arm64"], arm64)
        self.assertEqual(sorted(record["images"]), ["code-location", "dagster", "maintenance", "publisher"])
        names = [line.split("  ", 1)[1] for line in subjects]
        self.assertEqual(names, [f"ghcr.io/o/p:{self.COMMIT}-aws-publisher", "c", "aws-images.json"])

    def test_the_raon_task_image_is_recorded_under_this_commit_and_signed(self) -> None:
        raon = "sha256:" + "7" * 64
        taken = {"tag": "p", "digest": "sha256:" + "1" * 64, "source_commit": "d" * 40}
        record, subjects = self.join(self.built(taken), None, raon)
        self.assertIn(("docker", "buildx", "imagetools", "create", "--tag", f"ghcr.io/o/p:{self.COMMIT}-aws-raon",
                       f"ghcr.io/o/p@{raon}"), self.calls)
        self.assertEqual(record["images"]["raon"]["platforms"], ["linux/amd64"])
        self.assertEqual(record["images"]["raon"]["linux/amd64"], raon)
        self.assertIn(f"ghcr.io/o/p:{self.COMMIT}-aws-raon", [line.split("  ", 1)[1] for line in subjects])
        with self.assertRaises(SystemExit):
            self.join(self.built(taken), None, "latest")

    def test_a_publisher_taken_from_an_earlier_release_is_not_joined_or_signed_again(self) -> None:
        taken = {"tag": "p", "digest": "sha256:" + "7" * 64, "source_commit": "d" * 40}
        record, subjects = self.join(self.built(taken), None)
        self.assertFalse([call for call in self.calls if call[:3] == ("docker", "buildx", "imagetools")])
        self.assertEqual(record["images"]["publisher"], taken)
        self.assertEqual([line.split("  ", 1)[1] for line in subjects], ["c", "aws-images.json"])

    def test_a_built_publisher_without_the_release_s_digest_stops(self) -> None:
        with self.assertRaises(SystemExit):
            self.join(self.built({"linux/arm64": "sha256:" + "5" * 64}), None)

    def test_what_another_commit_built_stops(self) -> None:
        built = {**self.built({"linux/arm64": "sha256:" + "5" * 64}), "source_commit": "e" * 40}
        with self.assertRaises(SystemExit):
            self.join(built, "sha256:" + "6" * 64)


if __name__ == "__main__":
    unittest.main()
