"""The data host's last deploy (scripts/ops/retire-host-data-plane.sh, owner 2026-12-16, W136).

Nothing is turned off before the final dump of the host database is in the bucket with its checksum: until then the
step starts the dump's unit and says waiting. After it, the backup timers, the autodeploy and every container of the
data projects go, by Compose label, and a container of any other project (the AI node's) stays. These tests pin that
order with stub docker, systemctl and systemd-run.
"""

import os
import pathlib
import shutil
import stat
import subprocess
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = PLATFORM / "scripts/ops/retire-host-data-plane.sh"
PROJECTS = ["airflow", "foundation-platform-runtime", "identity-platform-runtime", "zitadel-platform",
            "foundation-platform-compute", "datahub"]
DONE = "control/evidence/host_final/2026-12-16-foundation.sha256.json"

STUBS = {
    "docker": """#!/usr/bin/env bash
set -u
case "$1" in
  run) cat "$STUB/listing" 2>/dev/null; exit 0 ;;
  ps)
    project="${4#label=com.docker.compose.project=}"
    for path in "$STUB"/containers/*; do
      [[ -e "$path" ]] || continue
      [[ "$(cat "$path")" == "$project" ]] && basename "$path"
    done
    exit 0 ;;
  rm)
    shift 2
    for id in "$@"; do rm "$STUB/containers/$id" && echo "$id" >> "$STUB/removed"; done
    exit 0 ;;
esac
exit 99
""",
    "systemctl": """#!/usr/bin/env bash
set -u
case "$1" in
  list-units) [[ -e "$STUB/dump-running" ]] && echo "foundation-host-final-dump.service loaded active running dump"; exit 0 ;;
  show) [[ -e "$STUB/units/$5" ]] && echo loaded || echo not-found ;;
  disable) echo "$3" >> "$STUB/disabled" ;;
  reset-failed) exit 0 ;;
  *) exit 99 ;;
esac
""",
    # --wait --pipe runs the check at once; --unit starts the dump and returns.
    "systemd-run": """#!/usr/bin/env bash
set -u
args=("$@")
for i in "${!args[@]}"; do
  [[ "${args[$i]}" == --unit=* ]] && { echo "${args[$i]#--unit=}" >> "$STUB/started"; exit 0; }
  [[ "${args[$i]}" == bash ]] && exec "${args[@]:$i}"
done
exit 99
""",
}


@unittest.skipUnless(shutil.which("bash") and os.name == "posix", "the script is bash on the host")
class RetireHostDataPlane(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.stub = pathlib.Path(self.tmp.name)
        for directory in ("bin", "containers", "units"):
            (self.stub / directory).mkdir()
        for name, body in STUBS.items():
            path = self.stub / "bin" / name
            path.write_text(body, encoding="utf-8")
            path.chmod(path.stat().st_mode | stat.S_IEXEC)
        for unit in ("foundation-autodeploy.timer", "foundation-postgres-backup.timer"):
            (self.stub / "units" / unit).touch()
        for number, project in enumerate(PROJECTS):
            self.container(f"c{number}", project)
        self.container("ai", "open-webui")

    def tearDown(self):
        self.tmp.cleanup()

    def container(self, container_id, project):
        (self.stub / "containers" / container_id).write_text(project, encoding="utf-8")

    def run_script(self):
        env = dict(os.environ, STUB=str(self.stub), PATH=f"{self.stub / 'bin'}:{os.environ['PATH']}",
                   FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT="https://lakehouse.invalid",
                   FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET="lakehouse",
                   FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID="id",
                   FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY="key")
        result = subprocess.run(["bash", str(SCRIPT)], capture_output=True, text=True, env=env, check=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def lines(self, name):
        path = self.stub / name
        return sorted(path.read_text(encoding="utf-8").split()) if path.exists() else []

    def test_without_the_dump_it_starts_the_dump_and_turns_nothing_off(self):
        out = self.run_script()
        self.assertIn("retire-host-data-plane dump: waiting (foundation-host-final-dump started)", out)
        self.assertEqual(self.lines("started"), ["foundation-host-final-dump"])
        self.assertEqual(self.lines("disabled"), [])
        self.assertEqual(self.lines("removed"), [])

    def test_while_the_dump_runs_it_waits(self):
        (self.stub / "dump-running").touch()
        out = self.run_script()
        self.assertIn("waiting (foundation-host-final-dump is running)", out)
        self.assertEqual(self.lines("started") + self.lines("disabled") + self.lines("removed"), [])

    def test_after_the_dump_the_data_plane_goes_and_the_ai_node_stays(self):
        (self.stub / "listing").write_text(f"{DONE}\n", encoding="utf-8")
        out = self.run_script()
        self.assertIn(f"retire-host-data-plane dump: {DONE}", out)
        self.assertEqual(self.lines("started"), [], "a finished dump is not taken again")
        self.assertEqual(self.lines("disabled"), ["foundation-autodeploy.timer", "foundation-postgres-backup.timer"])
        self.assertIn("retire-host-data-plane foundation-identity-backup.timer: gone", out)
        self.assertEqual(self.lines("removed"), sorted(f"c{number}" for number in range(len(PROJECTS))))
        for project in PROJECTS:
            self.assertIn(f"retire-host-data-plane {project}: removed", out)
        self.assertEqual([path.name for path in (self.stub / "containers").iterdir()], ["ai"])
        self.assertNotIn("waiting", self.run_script(), "a second run is done and says so")


if __name__ == "__main__":
    unittest.main()
