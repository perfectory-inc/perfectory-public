"""foundation-release.sh's loops over a release or host directory read its files from matched_files, which names none
for a glob that matched nothing: W130e (#2335) retired the release's last *.path unit and every host deploy stopped at
the unit install for four days, on `install: cannot stat '.../infra/systemd/*.path'` (2026-12-11 to 12-16, W136)."""

import pathlib
import re
import subprocess
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
RELEASE = PLATFORM / "scripts" / "deploy" / "foundation-release.sh"


def function(name):
    text = RELEASE.read_text(encoding="utf-8")
    found = re.search(rf"^{name}\(\) {{\n.*?^}}\n", text, re.S | re.M)
    if found is None:
        raise AssertionError(f"{name} is not in {RELEASE.name}")
    return found.group(0)


class AGlobThatMatchesNothingNamesNoFile(unittest.TestCase):
    def test_the_units_the_release_ships_without_a_path_unit(self):
        with tempfile.TemporaryDirectory() as root:
            systemd = pathlib.Path(root) / "infra" / "systemd"
            systemd.mkdir(parents=True)
            for name in ("foundation-a.service", "foundation-a.timer"):
                (systemd / name).write_text("[Unit]\n", encoding="utf-8")
            script = (function("matched_files") + 'mapfile -t units < <(matched_files "$1"/*.service "$1"/*.timer "$1"/*.path)\n'
                      'printf "%s\\n" "${units[@]##*/}"\n')
            listed = subprocess.run(["bash", "-c", "set -Eeuo pipefail\n" + script, "_", str(systemd)],
                                    check=True, capture_output=True, text=True).stdout.split()
        self.assertEqual(listed, ["foundation-a.service", "foundation-a.timer"])

    def test_an_empty_directory_names_none(self):
        with tempfile.TemporaryDirectory() as root:
            script = function("matched_files") + 'mapfile -t found < <(matched_files "$1"/*.conf)\necho "${#found[@]}"\n'
            count = subprocess.run(["bash", "-c", "set -Eeuo pipefail\n" + script, "_", root],
                                   check=True, capture_output=True, text=True).stdout.strip()
        self.assertEqual(count, "0")


if __name__ == "__main__":
    unittest.main()
