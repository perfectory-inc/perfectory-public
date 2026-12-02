"""Every image check of scripts/deploy/aws-images-build.py runs offline with a host name that resolves.

2026-12-02: release 092c53bf's maintenance check ran spark-submit under `docker run --network none`; the JVM asks for
the container's own name at start, which has no address without a network, and the release failed
(UnknownHostException, exit 1). Every check now takes OFFLINE: no network, and `--hostname localhost`, which every
container's /etc/hosts holds.
"""

from __future__ import annotations

import importlib.util
import re
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[4]
SCRIPT = ROOT / "scripts" / "deploy" / "aws-images-build.py"
CONFIG = "sha256:" + "a" * 64


def load():
    spec = importlib.util.spec_from_file_location("aws_images_build", SCRIPT)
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

    def test_the_code_location_and_instance_checks_run_offline(self) -> None:
        with mock.patch.object(self.module, "run", side_effect=self.run):
            self.module.loads_offline(Path("code-location.oci.tar"), CONFIG)
        runs = self.docker_runs()
        self.assertEqual(len(runs), 3)
        for call in runs:
            self.assert_offline(call)

    def test_the_migrator_check_runs_offline(self) -> None:
        refused = mock.Mock(returncode=1, stdout="", stderr="FOUNDATION_MIGRATOR_DATABASE_URL is required")
        with mock.patch.object(self.module, "run", side_effect=self.run), \
                mock.patch.object(self.module.subprocess, "run", return_value=refused) as started:
            self.module.migrator_starts(Path("runtime.oci.tar"), CONFIG)
        self.assert_offline(tuple(started.call_args.args[0]))

    def test_no_docker_run_names_the_network_but_through_offline(self) -> None:
        text = SCRIPT.read_text(encoding="utf-8")
        self.assertEqual(len(re.findall(r'"--network", "none"', text)), 1, "only OFFLINE names --network none")


PUBLISHER = ("publisher", "services/foundation-outbox-publisher/Dockerfile.lakehouse-control", ".", {})
RUNTIME = ("foundation-platform-runtime", "services/foundation-api/Dockerfile", ".", {})
TREE = "platforms/foundation-platform"


class ACheckRunBuildsOnlyWhatTheChangeReaches(unittest.TestCase):
    """--check-only --base: the publisher and the runtime (762 of the first check run's 893 seconds) come from main's
    newest release when the change touches none of their inputs."""

    def setUp(self) -> None:
        self.module = load()

    def test_an_image_s_inputs_are_what_its_dockerfile_copies_and_the_build_s_definitions(self) -> None:
        publisher = self.module.dockerfile_inputs(PUBLISHER[1], PUBLISHER[2])
        for expected in (f"{TREE}/crates", f"{TREE}/Cargo.lock", f"{TREE}/services", f"{TREE}/infra/lakehouse/contracts",
                         f"{TREE}/{PUBLISHER[1]}", f"{TREE}/.dockerignore", *self.module.BUILD_DEFINITIONS):
            self.assertIn(expected, publisher)
        self.assertFalse([path for path in publisher if "://" in path], "a pinned download is the Dockerfile's own")
        runtime = self.module.dockerfile_inputs(RUNTIME[1], RUNTIME[2])
        self.assertIn(f"{TREE}/migrations", runtime)
        self.assertIn(f"{TREE}/orchestration/jobs.v1.json", runtime)
        self.assertIn(f"{TREE}/infra/lakehouse/contracts/hub-lane-family-*.v1.json", runtime)

    def test_a_change_touches_an_image_by_path_by_directory_or_by_glob(self) -> None:
        runtime = self.module.dockerfile_inputs(RUNTIME[1], RUNTIME[2])
        self.assertTrue(self.module.touches({f"{TREE}/crates/x/src/lib.rs"}, runtime))
        self.assertTrue(self.module.touches({f"{TREE}/infra/lakehouse/contracts/hub-lane-family-a.v1.json"}, runtime))
        self.assertTrue(self.module.touches({"scripts/deploy/foundation-release-admission.py"}, runtime))
        self.assertFalse(self.module.touches({f"{TREE}/orchestration/dagster/Dockerfile.maintenance"}, runtime))
        self.assertFalse(self.module.touches({f"{TREE}/orchestration/dagster/aws/definitions.py"},
                                             self.module.dockerfile_inputs(PUBLISHER[1], PUBLISHER[2])))

    def test_only_untouched_images_come_from_main_s_release(self) -> None:
        record = {"source_commit": "c" * 40, "images": {
            "publisher": {"linux/arm64": "sha256:" + "1" * 64}, "runtime": {"linux/arm64": "sha256:" + "2" * 64}}}
        dagster_only = {f"{TREE}/orchestration/dagster/Dockerfile.maintenance"}
        with mock.patch.object(self.module, "changed_since", return_value=dagster_only), \
                mock.patch.object(self.module, "newest_record", return_value=record), \
                mock.patch("sys.stdout"):
            self.assertEqual(self.module.reusable("b" * 40, PUBLISHER, RUNTIME, Path(".")),
                             {"publisher": "sha256:" + "1" * 64, "runtime": "sha256:" + "2" * 64})
        with mock.patch.object(self.module, "changed_since", return_value={f"{TREE}/migrations/1_a.sql"}), \
                mock.patch.object(self.module, "newest_record", return_value=record), \
                mock.patch("sys.stdout"):
            self.assertEqual(self.module.reusable("b" * 40, PUBLISHER, RUNTIME, Path(".")),
                             {"publisher": "sha256:" + "1" * 64})
        # No base (a run by hand) or no answer from git: every image is built.
        self.assertEqual(self.module.reusable(None, PUBLISHER, RUNTIME, Path(".")), {})
        with mock.patch.object(self.module, "changed_since", return_value=dagster_only), \
                mock.patch.object(self.module, "newest_record", return_value=None):
            self.assertEqual(self.module.reusable("b" * 40, PUBLISHER, RUNTIME, Path(".")), {})

    def test_the_workflow_passes_the_pull_request_s_base(self) -> None:
        workflow = (ROOT / ".github" / "workflows" / "foundation-ci.yml").read_text(encoding="utf-8")
        self.assertIn("BASE: ${{ github.event.pull_request.base.sha }}", workflow)
        self.assertIn('aws-images-build.py --check-only --base "$BASE"', workflow)


if __name__ == "__main__":
    unittest.main()
