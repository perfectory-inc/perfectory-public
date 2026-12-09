"""The AI node boots only a kernel that has the installed NVIDIA driver's module (scripts/ops/ai-node-boot-kernel.sh).

2026-12-09 (W133, measured read-only): unattended-upgrades had installed kernel 6.8.0-151 while the driver
(595.71.05) and its prebuilt modules stayed back, and GRUB booted the newest kernel, so the next reboot would have
come up with no NVIDIA module. These tests pin that GRUB then boots its saved entry on the wanted kernel while it has
the driver's module, else on the newest kernel that has it; that with none GRUB is left as it was and the step fails;
that apt re-runs it after every package change; and that the deploy's copy wants the node contract's kernel.
"""

import json
import os
import pathlib
import shutil
import stat
import subprocess
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
ROOT = PLATFORM.parents[1]
SCRIPT = PLATFORM / "scripts/ops/ai-node-boot-kernel.sh"
NODE = json.loads((ROOT / "platforms/intelligence-platform/config/ai-node.contract.json").read_text(encoding="utf-8"))
UUID = "00000000-0000-4000-8000-000000000000"
SAVED = 'set default="${saved_entry}"'

STUBS = {
    # The installed driver: $STUB/driver holds dpkg-query's lines for nvidia-kernel-common-*.
    "dpkg-query": 'cat "$STUB/driver"\n',
    # A kernel's module: $STUB/modules/<kernel> holds its version; none means modinfo finds no module.
    "modinfo": '[[ -f "$STUB/modules/$2" ]] || exit 1\ncat "$STUB/modules/$2"\n',
    # grub-mkconfig: the drop-in's GRUB_DEFAULT=saved becomes a menu that boots the saved entry.
    "update-grub": 'echo update-grub >> "$STUB/calls"\n'
                   'if grep -q -x GRUB_DEFAULT=saved "$AI_NODE_BOOT_ROOT"/etc/default/grub.d/*.cfg 2>/dev/null; then\n'
                   "  sed -i 's/^set default=.*/set default=\"${saved_entry}\"/' \"$AI_NODE_BOOT_ROOT/boot/grub/grub.cfg\"\n"
                   'fi\n',
    "grub-editenv": 'cat "$1" 2>/dev/null\n',
    "grub-set-default": 'echo "grub-set-default $*" >> "$STUB/calls"\n'
                        'printf "saved_entry=%s\\n" "$2" > "${1#--boot-directory=}/grub/grubenv"\n',
    "grub-reboot": 'echo "grub-reboot $*" >> "$STUB/calls"\n'
                   'printf "next_entry=%s\\n" "$2" >> "${1#--boot-directory=}/grub/grubenv"\n',
    "apt-config": 'echo "apt-config $*" >> "$STUB/calls"\n',
    "logger": 'echo "logger $*" >> "$STUB/calls"\n',
}


def menu(kernels):
    lines = ['set default="0"', f"menuentry 'Ubuntu' $menuentry_id_option 'gnulinux-simple-{UUID}' {{", "}",
             f"submenu 'Advanced options for Ubuntu' $menuentry_id_option 'gnulinux-advanced-{UUID}' {{"]
    for kernel in kernels:
        lines += [f"\tmenuentry 'Ubuntu, with Linux {kernel}' --class ubuntu $menuentry_id_option "
                  f"'gnulinux-{kernel}-advanced-{UUID}' {{", "\t}",
                  f"\tmenuentry 'Ubuntu, with Linux {kernel} (recovery mode)' $menuentry_id_option "
                  f"'gnulinux-{kernel}-recovery-{UUID}' {{", "\t}"]
    return "\n".join(lines + ["}"]) + "\n"


def entry(kernel):
    return f"gnulinux-advanced-{UUID}>gnulinux-{kernel}-advanced-{UUID}"


class TheDeploysCopy(unittest.TestCase):
    def test_it_wants_the_node_contract_s_kernel(self):
        line = next(line for line in SCRIPT.read_text(encoding="utf-8").splitlines()
                    if line.startswith("contract_kernel="))
        self.assertEqual(line, f"contract_kernel={NODE['gpu_unit']['kernel']}")

    def test_the_deploy_runs_it_as_a_one_off_step_on_its_own_inputs(self):
        steps = json.loads((PLATFORM / "config/deploy-steps.contract.json").read_text(encoding="utf-8"))["steps"]
        self.assertEqual(steps["ai-node-boot-kernel"]["inputs"], ["scripts/ops/ai-node-boot-kernel.sh"])
        release = (PLATFORM / "scripts/deploy/foundation-release.sh").read_text(encoding="utf-8")
        self.assertIn('run_one_off_step "ai-node-boot-kernel"', release)


@unittest.skipUnless(shutil.which("bash") and os.name == "posix", "the script is bash on the host")
class TheBootKernel(unittest.TestCase):
    # The node as measured: 124 runs, 136 has the module too, 151 came without one.
    KERNELS = ("6.8.0-124-generic", "6.8.0-136-generic", "6.8.0-151-generic")

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.stub = pathlib.Path(self.tmp.name) / "stub"
        self.root = pathlib.Path(self.tmp.name) / "root"
        (self.stub / "bin").mkdir(parents=True)
        (self.stub / "modules").mkdir()
        for name, body in STUBS.items():
            path = self.stub / "bin" / name
            path.write_text("#!/usr/bin/env bash\n" + body, encoding="utf-8")
            path.chmod(path.stat().st_mode | stat.S_IEXEC)
        (self.root / "boot/grub").mkdir(parents=True)
        for kernel in self.KERNELS:
            (self.root / f"boot/vmlinuz-{kernel}").write_text("", encoding="utf-8")
        (self.root / "boot/grub/grub.cfg").write_text(menu(self.KERNELS), encoding="utf-8")
        self.driver("595.71.05-0ubuntu0.24.04.1")
        self.module("6.8.0-124-generic", "595.71.05")
        self.module("6.8.0-136-generic", "595.71.05")

    def tearDown(self):
        self.tmp.cleanup()

    def driver(self, version):
        (self.stub / "driver").write_text(f"ii  {version}\nun  \n", encoding="utf-8")

    def module(self, kernel, version):
        (self.stub / "modules" / kernel).write_text(version + "\n", encoding="utf-8")

    def run_script(self, *args):
        env = dict(os.environ, STUB=str(self.stub), AI_NODE_BOOT_ROOT=str(self.root),
                   PATH=f"{self.stub / 'bin'}:{os.environ['PATH']}")
        return subprocess.run(["bash", str(SCRIPT), *args], capture_output=True, text=True, env=env, check=False)

    def saved(self):
        path = self.root / "boot/grub/grubenv"
        return path.read_text(encoding="utf-8").strip() if path.exists() else ""

    def calls(self):
        path = self.stub / "calls"
        return path.read_text(encoding="utf-8").splitlines() if path.exists() else []

    def test_the_deploy_step_boots_the_contract_s_kernel_and_reads_it_back(self):
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        kernel = NODE["gpu_unit"]["kernel"]
        self.assertEqual(self.saved(), f"saved_entry={entry(kernel)}")
        self.assertIn(f"boots {kernel} (NVIDIA 595.71.05; saved_entry={entry(kernel)}, grub.cfg boots the saved "
                      "entry)", result.stdout)
        self.assertIn(SAVED, (self.root / "boot/grub/grub.cfg").read_text(encoding="utf-8"))
        self.assertEqual((self.root / "etc/default/grub.d/99-perfectory-ai-node-boot-kernel.cfg")
                         .read_text(encoding="utf-8").splitlines()[-1], "GRUB_DEFAULT=saved")
        self.assertEqual((self.root / "etc/perfectory-ai-node/boot-kernel").read_text(encoding="utf-8"), kernel + "\n")
        installed = self.root / "usr/local/sbin/perfectory-ai-node-boot-kernel"
        self.assertEqual(installed.read_bytes(), SCRIPT.read_bytes())
        hook = (self.root / "etc/apt/apt.conf.d/99perfectory-ai-node-boot-kernel").read_text(encoding="utf-8")
        self.assertIn('DPkg::Post-Invoke { "if [ -x /usr/local/sbin/perfectory-ai-node-boot-kernel ]; then '
                      '/usr/local/sbin/perfectory-ai-node-boot-kernel apply', hook)
        self.assertEqual([call.split()[0] for call in self.calls()], ["apt-config", "update-grub", "grub-set-default"])

        # Again: nothing is written or regenerated.
        (self.stub / "calls").unlink()
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.calls(), [])

    def test_a_wanted_kernel_without_the_module_boots_the_newest_kernel_that_has_it(self):
        result = self.run_script("want", "6.8.0-151-generic")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.saved(), f"saved_entry={entry('6.8.0-136-generic')}")
        self.assertIn("the wanted 6.8.0-151-generic lacks that module", result.stdout)

    def test_a_module_of_another_driver_version_is_no_module(self):
        # What the driver's next version does to the old kernels' modules: 151's arrives, 124's and 136's go stale.
        self.driver("595.112.07-0ubuntu0.24.04.1")
        self.module("6.8.0-151-generic", "595.112.07")
        result = self.run_script("want", "6.8.0-124-generic")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.saved(), f"saved_entry={entry('6.8.0-151-generic')}")

    def test_with_no_kernel_that_has_the_module_grub_is_left_as_it_was(self):
        self.driver("595.112.07-0ubuntu0.24.04.1")
        result = self.run_script()
        self.assertEqual(result.returncode, 1)
        self.assertIn("no installed kernel has the NVIDIA 595.112.07 module; GRUB is left as it is", result.stderr)
        self.assertEqual(self.saved(), "")
        self.assertNotIn("update-grub", self.calls())
        self.assertIn('set default="0"', (self.root / "boot/grub/grub.cfg").read_text(encoding="utf-8"))

    def test_with_no_single_driver_nothing_changes(self):
        (self.stub / "driver").write_text("ii  595.71.05-0ubuntu0.24.04.1\nii  595.112.07-0ubuntu0.24.04.1\n",
                                          encoding="utf-8")
        result = self.run_script("apply")
        self.assertEqual(result.returncode, 1)
        self.assertEqual(self.saved(), "")

    def test_a_kernel_missing_from_grub_s_menu_is_not_booted(self):
        (self.root / "boot/grub/grub.cfg").write_text(menu(self.KERNELS[1:]), encoding="utf-8")
        result = self.run_script("want", "6.8.0-124-generic")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.saved(), f"saved_entry={entry('6.8.0-136-generic')}")

    def test_the_guard_says_whether_a_kernel_has_the_module(self):
        self.assertEqual(self.run_script("check", "6.8.0-136-generic").returncode, 0)
        refused = self.run_script("check", "6.8.0-151-generic")
        self.assertEqual(refused.returncode, 1)
        self.assertIn("6.8.0-151-generic lacks the NVIDIA 595.71.05 module", refused.stderr)
        self.assertEqual(self.saved(), "")

    def test_a_try_boots_a_kernel_with_the_module_once_and_keeps_the_saved_entry(self):
        self.assertEqual(self.run_script("want", "6.8.0-136-generic").returncode, 0)
        refused = self.run_script("try", "6.8.0-151-generic")
        self.assertEqual(refused.returncode, 1)
        self.assertFalse([call for call in self.calls() if call.startswith("grub-reboot")])
        result = self.run_script("try", "6.8.0-124-generic")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.saved().splitlines(), [f"saved_entry={entry('6.8.0-136-generic')}",
                                                     f"next_entry={entry('6.8.0-124-generic')}"])
        self.assertIn(f"then the saved entry {entry('6.8.0-136-generic')}", result.stdout)

    def test_only_a_kernel_release_is_taken(self):
        for argument in ("../../etc/passwd", "6.8.0-124-generic; reboot", ""):
            with self.subTest(argument):
                self.assertEqual(self.run_script("want", argument).returncode, 1)
        self.assertEqual(self.run_script("apply", "extra").returncode, 1)
        self.assertFalse((self.root / "etc/perfectory-ai-node/boot-kernel").exists())


if __name__ == "__main__":
    unittest.main()
