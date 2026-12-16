"""A retiring host's release is refused at the staging smoke (scripts/deploy/foundation-release.sh, W136 2026-12-16).

The data host's /data filled and every deploy failed building the staging smoke's image; config/deploy-steps.contract.json
host_retiring makes foundation-deploy.sh run only the shutdown, and the smoke refuse such a release before building.
"""

import json
import pathlib
import re
import shlex
import shutil
import subprocess
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]

class ARetiringReleaseIsRefusedAtTheSmoke(unittest.TestCase):
    """The deploy the host trusted before a retiring release runs its steps 2-3 and then this release's
    staging-smoke (foundation-release.sh): it refuses before building anything, so that deploy stops before
    writing to the host's full /data and the next attempt, run by the retiring release's own deploy, shuts the
    host down. The functions are run on their own against stand-ins for what they call."""

    def smoke(self, contract):
        root = pathlib.Path(tempfile.mkdtemp(prefix="retiring-smoke-"))
        self.addCleanup(shutil.rmtree, root, True)
        if contract is not None:
            (root / "config").mkdir()
            (root / "config/deploy-steps.contract.json").write_text(json.dumps(contract))
        text = (PLATFORM / "scripts/deploy/foundation-release.sh").read_text(encoding="utf-8")
        functions = "".join(re.search(rf"^{name}\(\) {{\n.*?^}}\n", text, re.S | re.M).group(0)
                            for name in ("host_retiring", "staging_smoke"))
        script = (
            "set -euo pipefail\nrequire_release_id() { :; }\nassert_installed_release() { :; }\n"
            f"release_path() {{ echo {shlex.quote(root.as_posix())}; }}\n"
            "systemd-run() { echo smoke ran; }\ninstall() { :; }\n"
            f"staging_smoke_off_switch={shlex.quote((root / 'off').as_posix())}\n"
            + functions + 'staging_smoke "$1"\n')
        return subprocess.run(["bash", "-c", script, "smoke", "a" * 40], capture_output=True, text=True,
                              check=False, timeout=60)

    def test_a_retiring_release_is_refused_before_the_smoke_builds(self):
        refused = self.smoke({"host_retiring": True})
        self.assertEqual(refused.returncode, 1, refused.stdout + refused.stderr)
        self.assertNotIn("smoke ran", refused.stdout)
        self.assertIn("the host is retiring", refused.stderr)

    def test_the_repository_says_the_host_is_retiring(self):
        contract = json.loads((PLATFORM / "config/deploy-steps.contract.json").read_text(encoding="utf-8"))
        self.assertIs(contract["host_retiring"], True)



if __name__ == "__main__":
    unittest.main()
