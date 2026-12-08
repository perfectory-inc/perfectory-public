"""The one-off that confines the hand-installed LiteLLM gateway to loopback (scripts/ops/confine-hand-installed-litellm.sh).

2026-12-09 (W133): the gateway an operator installed by hand on ai-server listened on 0.0.0.0:4000 with no master
key, so anyone on the LAN could call the local models; every request in its journal came from 127.0.0.1. These
tests pin that the deploy binds it to 127.0.0.1 with a drop-in and never edits the hand unit; that a unit whose
command is not the measured one is left; that a restart waits while a connection is open; and that a gateway
still listening beyond loopback after the restart fails the step, so the next deploy runs it again.
"""

import os
import pathlib
import shutil
import stat
import subprocess
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = PLATFORM / "scripts/ops/confine-hand-installed-litellm.sh"
MEASURED = "/opt/litellm/venv/bin/litellm --config /etc/litellm/config.yaml --host 0.0.0.0 --port 4000"
CONFINED = MEASURED.replace("--host 0.0.0.0", "--host 127.0.0.1")

SYSTEMCTL = """#!/usr/bin/env bash
# A stub systemctl: a restart moves the listener to $STUB/after-restart and ends the process of $STUB/open
# unless $STUB/open-survives says it stays.
echo "$*" >> "$STUB/systemctl"
if [[ "$1" == try-restart ]]; then
  cp "$STUB/after-restart" "$STUB/listeners"
  [[ -f "$STUB/open-survives" ]] || rm -f "$STUB/open"
fi
exit 0
"""

SS = """#!/usr/bin/env bash
# A stub ss: -l reads $STUB/listeners (one "LISTEN 0 4096 <address> 0.0.0.0:*" line each), established reads
# $STUB/connections.
if [[ "$1" == -Hltn ]]; then cat "$STUB/listeners" 2>/dev/null; else cat "$STUB/connections" 2>/dev/null; fi
exit 0
"""

PGREP = """#!/usr/bin/env bash
# A stub pgrep: $STUB/open holds the pids running the asked command line (its last argument is recorded).
echo "${@: -1}" > "$STUB/pgrep"
[[ -f "$STUB/open" ]] && cat "$STUB/open"
"""


def listen(address):
    return f"LISTEN 0 4096 {address} 0.0.0.0:*\n"


@unittest.skipUnless(shutil.which("bash") and os.name == "posix", "the script is bash on the host")
class ConfineHandInstalledLitellm(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.stub = pathlib.Path(self.tmp.name)
        (self.stub / "bin").mkdir()
        for name, text in (("systemctl", SYSTEMCTL), ("ss", SS), ("pgrep", PGREP)):
            path = self.stub / "bin" / name
            path.write_text(text, encoding="utf-8")
            path.chmod(path.stat().st_mode | stat.S_IEXEC)
        self.unit = self.stub / "litellm.service"
        self.unit_text = f"[Service]\nUser=perfectory\nExecStart={MEASURED}\n"
        self.unit.write_text(self.unit_text, encoding="utf-8")
        self.dropin = self.stub / "litellm.service.d" / "10-loopback.conf"
        self.write("listeners", listen("0.0.0.0:4000"))
        self.write("after-restart", listen("127.0.0.1:4000"))
        self.write("open", "4242\n")

    def tearDown(self):
        self.tmp.cleanup()

    def write(self, name, text):
        (self.stub / name).write_text(text, encoding="utf-8")

    def run_script(self):
        env = dict(os.environ, STUB=str(self.stub), PATH=f"{self.stub / 'bin'}:{os.environ['PATH']}",
                   CONFINE_LITELLM_UNIT_FILE=str(self.unit), CONFINE_LITELLM_DROPIN_DIR=str(self.dropin.parent),
                   CONFINE_LITELLM_WAIT_SECONDS="2")
        return subprocess.run(["bash", str(SCRIPT)], capture_output=True, text=True, env=env, check=False)

    def calls(self):
        path = self.stub / "systemctl"
        return path.read_text(encoding="utf-8").splitlines() if path.exists() else []

    def test_the_open_gateway_is_bound_to_loopback_by_a_drop_in_and_the_hand_unit_is_untouched(self):
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("confined (restarted, listens on 127.0.0.1:4000 only)", result.stdout)
        self.assertEqual(self.dropin.read_text(encoding="utf-8").splitlines()[1:],
                         ["[Service]", "ExecStart=", f"ExecStart={CONFINED}"])
        self.assertEqual(self.unit.read_text(encoding="utf-8"), self.unit_text)
        self.assertEqual(self.calls(), ["daemon-reload", "try-restart litellm.service"])
        self.assertEqual((self.stub / "pgrep").read_text(encoding="utf-8").strip(),
                         MEASURED.removeprefix("/opt/litellm/venv/bin/"))
        # Run again: already on loopback, so nothing is restarted.
        result = self.run_script()
        self.assertIn("confined (listens on 127.0.0.1:4000 only)", result.stdout)
        self.assertEqual(self.calls().count("try-restart litellm.service"), 1)

    def test_a_unit_with_another_command_is_kept_and_a_missing_one_is_gone(self):
        self.unit.write_text("[Service]\nExecStart=/usr/bin/other --host 0.0.0.0\n", encoding="utf-8")
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("kept, its ExecStart is not the measured one: /usr/bin/other --host 0.0.0.0", result.stdout)
        self.assertFalse(self.dropin.exists())
        self.assertEqual(self.calls(), [])

        self.unit.unlink()
        self.assertIn("confine-hand-installed-litellm: gone", self.run_script().stdout)

    def test_a_restart_waits_while_a_connection_is_open(self):
        self.write("connections", "ESTAB 0 0 127.0.0.1:4000 127.0.0.1:5555\n")
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("waiting, 1 established connection(s) on :4000", result.stdout)
        self.assertTrue(self.dropin.exists())
        self.assertNotIn("try-restart litellm.service", self.calls())

    def test_a_process_of_the_open_command_not_yet_listening_is_restarted(self):
        # A snapshot of the port alone read a gateway that had not bound yet as confined (security review).
        self.write("listeners", "")
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("confined (restarted, listens on 127.0.0.1:4000 only)", result.stdout)
        self.assertIn("try-restart litellm.service", self.calls())

    def test_a_stopped_service_gets_the_drop_in_and_is_not_started(self):
        self.write("listeners", "")
        (self.stub / "open").unlink()
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("confined (the drop-in is in place; nothing listens on :4000)", result.stdout)
        self.assertTrue(self.dropin.exists())
        self.assertNotIn("try-restart litellm.service", self.calls())

    def test_a_gateway_still_wide_open_or_silent_after_the_restart_fails_the_step(self):
        self.write("after-restart", listen("0.0.0.0:4000"))
        result = self.run_script()
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("failed, it still listens on 0.0.0.0:4000", result.stderr)

        self.write("listeners", listen("0.0.0.0:4000"))
        self.write("after-restart", "")
        result = self.run_script()
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("failed, nothing listens on :4000 2 s after the restart", result.stderr)

        self.write("listeners", listen("0.0.0.0:4000"))
        self.write("after-restart", listen("127.0.0.1:4000"))
        self.write("open", "4242\n")
        (self.stub / "open-survives").touch()
        result = self.run_script()
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("failed, a process still runs the open command: 4242", result.stderr)


if __name__ == "__main__":
    unittest.main()
