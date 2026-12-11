"""The one-off that takes the host's staff plane away (scripts/ops/retire-host-staff-plane.sh, W130e).

The AWS staff task serves foundation-api and the Dawneer console (aws-platform staff.serving and console_cutover), so
the host's copies, their identity relays and the console's tunnel connector are removed by their Compose labels. These
tests pin that only those services of the runtime project are touched, and that the line says gone once they are.
"""

import os
import pathlib
import shutil
import stat
import subprocess
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = PLATFORM / "scripts/ops/retire-host-staff-plane.sh"
RETIRED = ["foundation-api", "identity-zitadel-loopback", "identity-api-loopback", "dawneer", "console-tunnel"]

DOCKER = """#!/usr/bin/env bash
# A stub docker: containers are files under $STUB/containers/<id> holding "<project>|<service>".
set -u
if [[ "$1 $2" == "ps -aq" ]]; then
  project="${4#label=com.docker.compose.project=}" service="${6#label=com.docker.compose.service=}"
  for path in "$STUB"/containers/*; do
    [[ -e "$path" ]] || continue
    [[ "$(cat "$path")" == "$project|$service" ]] && basename "$path"
  done
  exit 0
fi
if [[ "$1 $2" == "rm -f" ]]; then
  shift 2
  for id in "$@"; do rm "$STUB/containers/$id" && echo "$id" >> "$STUB/removed"; done
  exit 0
fi
exit 99
"""


@unittest.skipUnless(shutil.which("bash") and os.name == "posix", "the script is bash on the host")
class RetireHostStaffPlane(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.stub = pathlib.Path(self.tmp.name)
        (self.stub / "bin").mkdir()
        (self.stub / "containers").mkdir()
        docker = self.stub / "bin" / "docker"
        docker.write_text(DOCKER, encoding="utf-8")
        docker.chmod(docker.stat().st_mode | stat.S_IEXEC)

    def tearDown(self):
        self.tmp.cleanup()

    def container(self, container_id, service, project="foundation-platform-runtime"):
        (self.stub / "containers" / container_id).write_text(f"{project}|{service}", encoding="utf-8")

    def run_script(self):
        env = dict(os.environ, STUB=str(self.stub), PATH=f"{self.stub / 'bin'}:{os.environ['PATH']}")
        return subprocess.run(["bash", str(SCRIPT)], capture_output=True, text=True, env=env, check=False)

    def removed(self):
        path = self.stub / "removed"
        return sorted(path.read_text(encoding="utf-8").split()) if path.exists() else []

    def test_the_staff_plane_goes_and_the_database_and_other_projects_stay(self):
        for number, service in enumerate(RETIRED):
            self.container(f"c{number}", service)
        self.container("db", "postgres")
        self.container("other", "foundation-api", project="someone-else")
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.removed(), sorted(f"c{number}" for number in range(len(RETIRED))))
        for service in RETIRED:
            self.assertIn(f"retire-host-staff-plane {service}: removed", result.stdout)
        self.assertEqual(sorted(path.name for path in (self.stub / "containers").iterdir()), ["db", "other"])

    def test_a_second_run_says_gone(self):
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        for service in RETIRED:
            self.assertIn(f"retire-host-staff-plane {service}: gone", result.stdout)

    def test_the_release_runs_it_and_starts_no_api_or_console(self):
        release = (PLATFORM / "scripts/deploy/foundation-release.sh").read_text(encoding="utf-8")
        self.assertIn('run_one_off_step "retire-host-staff-plane"', release)
        for started in ("up -d --wait foundation-api", "identity-zitadel-loopback", "--profile console"):
            self.assertNotIn(started, release)
        runtime = (PLATFORM / "scripts/deploy/foundation-runtime.sh").read_text(encoding="utf-8")
        self.assertNotIn("bridge.yml", runtime)
        self.assertNotIn("compose.console.yml", runtime)


if __name__ == "__main__":
    unittest.main()
