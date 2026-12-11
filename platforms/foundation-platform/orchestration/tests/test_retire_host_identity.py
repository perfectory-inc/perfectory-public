"""The one-off that takes the host's identity runtime away (scripts/ops/retire-host-identity.sh, W130e).

Identity serves from AWS (id.perfectory.io, the ledger restored there, the owner signed in there), so the host's
Compose projects identity-platform-runtime and zitadel-platform are removed: their containers, never their volumes,
which stay until the rollback window ends. These tests pin that only those projects are touched.
"""

import os
import pathlib
import shutil
import stat
import subprocess
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = PLATFORM / "scripts/ops/retire-host-identity.sh"

DOCKER = """#!/usr/bin/env bash
# A stub docker: containers are files under $STUB/containers/<id> holding their Compose project.
set -u
if [[ "$1 $2" == "ps -aq" ]]; then
  project="${4#label=com.docker.compose.project=}"
  for path in "$STUB"/containers/*; do
    [[ -e "$path" ]] || continue
    [[ "$(cat "$path")" == "$project" ]] && basename "$path"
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
class RetireHostIdentity(unittest.TestCase):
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

    def container(self, container_id, project):
        (self.stub / "containers" / container_id).write_text(project, encoding="utf-8")

    def run_script(self):
        env = dict(os.environ, STUB=str(self.stub), PATH=f"{self.stub / 'bin'}:{os.environ['PATH']}")
        return subprocess.run(["bash", str(SCRIPT)], capture_output=True, text=True, env=env, check=False)

    def test_both_projects_go_and_nothing_else(self):
        for container_id, project in (("api", "identity-platform-runtime"), ("idb", "identity-platform-runtime"),
                                      ("zitadel", "zitadel-platform"), ("zdb", "zitadel-platform"),
                                      ("postgres", "foundation-platform-runtime"), ("airflow", "airflow")):
            self.container(container_id, project)
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("retire-host-identity identity-platform-runtime: removed 2 container(s); volumes kept", result.stdout)
        self.assertIn("retire-host-identity zitadel-platform: removed 2 container(s); volumes kept", result.stdout)
        self.assertEqual(sorted(path.name for path in (self.stub / "containers").iterdir()), ["airflow", "postgres"])

    def test_a_second_run_says_gone(self):
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("retire-host-identity identity-platform-runtime: gone", result.stdout)
        self.assertIn("retire-host-identity zitadel-platform: gone", result.stdout)

    def test_the_release_runs_it_and_the_host_backs_up_no_identity_database(self):
        release = (PLATFORM / "scripts/deploy/foundation-release.sh").read_text(encoding="utf-8")
        self.assertIn('run_one_off_step "retire-host-identity"', release)
        self.assertNotIn("foundation-identity-backup", release)
        self.assertFalse((PLATFORM / "infra/systemd/foundation-identity-backup.timer").exists())


if __name__ == "__main__":
    unittest.main()
