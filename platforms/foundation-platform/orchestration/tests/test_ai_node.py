"""The AI node's pieces agree: the fixed layer's ci.ai_node, the platform stack's ai_node, the node's own
contract (platforms/intelligence-platform/config/ai-node.contract.json), its playbook and the host's one-off step
that registers it."""

from __future__ import annotations

import fnmatch
import json
import os
import pathlib
import re
import shutil
import stat
import subprocess
import tempfile
import unittest

import jinja2

ROOT = pathlib.Path(__file__).resolve().parents[4]
PLATFORM = ROOT / "platforms" / "foundation-platform"
INTELLIGENCE = ROOT / "platforms" / "intelligence-platform"


def load(path: pathlib.Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


AWS = load(PLATFORM / "config" / "aws-platform.contract.json")
NODE = load(INTELLIGENCE / "config" / "ai-node.contract.json")
FIXED = AWS["ci"]["ai_node"]
STACK = AWS["ai_node"]


class TheContractsAgree(unittest.TestCase):
    def test_the_document_runs_a_playbook_that_exists_with_what_it_reads_checked_out(self) -> None:
        playbook = ROOT / FIXED["playbook"]
        self.assertTrue(playbook.is_file(), playbook)
        self.assertTrue(any(FIXED["playbook"].startswith(path) for path in FIXED["sparse"]))
        self.assertIn("platforms/intelligence-platform/config/", FIXED["sparse"])
        self.assertIn("../../config/ai-node.contract.json", playbook.read_text(encoding="utf-8"))
        self.assertTrue((playbook.parent / "templates" / "amazon-cloudwatch-agent.json.j2").is_file())

    def test_the_agent_sends_to_the_stack_s_log_groups_under_the_node_s_name(self) -> None:
        monitoring = NODE["monitoring"]
        self.assertEqual(monitoring["log_group_prefix"], FIXED["log_group_prefix"])
        self.assertEqual(sorted(monitoring["logs"]), sorted(STACK["log_groups"]))
        self.assertEqual(NODE["host"]["hostname"], STACK["host"])
        self.assertEqual(monitoring["region"], AWS["region"])
        self.assertIn("/", monitoring["disks"])
        # Every file system the agent measures has its full-disk alarm, and no alarm watches one it does not.
        self.assertEqual(sorted(STACK["alarms"]["disk_percent"]), sorted(monitoring["disks"]))
        playbook = (INTELLIGENCE / "infra" / "ai-node" / "site.yml").read_text(encoding="utf-8")
        self.assertIn('AWS_REGION: "{{ contract.monitoring.region }}"', playbook)
        self.assertIn('changed_when: (cloudwatch_agent.stdout | from_json).status != "running"', playbook)

    def test_the_owner_s_other_project_is_preserved(self) -> None:
        self.assertIn("/data/icity-*", [entry["path"] for entry in NODE["foreign_data"]])

    def test_the_retired_host_s_units_go_but_the_model_runtime_s_failure_unit_stays(self) -> None:
        retired = NODE["retired_host_units"]
        runtime = (PLATFORM / "infra" / "systemd" / "intelligence-model-runtime-ollama.service").read_text(encoding="utf-8")
        [named] = re.findall(r"^OnFailure=(\S+?)%n\.service$", runtime, re.MULTILINE)
        self.assertIn(f"{named}.service", retired["keep"])
        self.assertFalse(fnmatch.fnmatch("intelligence-model-runtime-ollama.service", retired["pattern"]))
        playbook = (INTELLIGENCE / "infra" / "ai-node" / "site.yml").read_text(encoding="utf-8")
        self.assertIn("contract.retired_host_units.pattern", playbook)
        self.assertIn("contract.retired_host_units.keep", playbook)

    def test_the_retired_host_s_paths_are_exact_and_never_the_owner_s_other_project(self) -> None:
        paths = NODE["retired_host_paths"]["paths"]
        self.assertEqual(len(paths), len(set(paths)))
        for path in paths:
            self.assertTrue(path.startswith("/") and not set("*?[") & set(path), path)
            self.assertFalse(any(fnmatch.fnmatch(path, entry["path"]) or path.startswith(entry["path"].rstrip("*"))
                                 for entry in NODE["foreign_data"]), path)
        playbook = (INTELLIGENCE / "infra" / "ai-node" / "site.yml").read_text(encoding="utf-8")
        self.assertIn('loop: "{{ contract.retired_host_paths.paths }}"', playbook)

    def test_every_log_has_the_contract_s_bound(self) -> None:
        limits = NODE["log_limits"]
        playbook = (INTELLIGENCE / "infra" / "ai-node" / "site.yml").read_text(encoding="utf-8")
        # Docker's data stays on the HDD and every container's log is bounded.
        self.assertTrue(limits["docker"]["data-root"].startswith("/data/"))
        self.assertEqual(limits["docker"]["log-driver"], "json-file")
        self.assertEqual(sorted(limits["docker"]["log-opts"]), ["max-file", "max-size"])
        self.assertIn('content: "{{ contract.log_limits.docker | to_nice_json }}\\n"', playbook)
        self.assertIn("notify: Restart Docker", playbook)
        # The journal's drop-in replaces the retired host's, and renders as journald reads it.
        self.assertIn("/etc/systemd/journald.conf.d/50-foundation-retention.conf", NODE["retired_host_paths"]["paths"])
        [journal] = re.findall(r'^        content: "(\[Journal\].*)"$', playbook, re.MULTILINE)
        rendered = jinja2.Template(journal.replace("\\n", "\n")).render(contract=NODE)
        self.assertEqual(rendered, "[Journal]\n" + "".join(f"{k}={v}\n" for k, v in limits["journal"].items()))
        self.assertIn("notify: Restart journald", playbook)
        # logrotate reads its directory in name order, so the global maxsize comes before every package's file.
        self.assertIn("dest: /etc/logrotate.d/00-perfectory-max-size", playbook)
        self.assertLess("00-perfectory-max-size", "alternatives")
        self.assertRegex(limits["rotate_max_size"], r"^[0-9]+[kMG]$")

    def test_every_agent_is_pinned_by_version_and_sha256(self) -> None:
        for name, agent in NODE["agents"].items():
            self.assertRegex(agent["sha256"], r"^[0-9a-f]{64}$", name)
            self.assertTrue(agent["url"].startswith("https://"), name)
            self.assertIn(f"/{agent['version']}/", agent["url"], name)


class TheRegistrationStep(unittest.TestCase):
    SCRIPT = PLATFORM / "scripts" / "ops" / "register-ai-node.sh"

    def test_its_ssm_agent_is_the_node_contract_s(self) -> None:
        text = self.SCRIPT.read_text(encoding="utf-8")
        agent = NODE["agents"]["amazon-ssm-agent"]
        found = {key: re.search(rf"^agent_{key}=(\S+)$", text, re.MULTILINE).group(1) for key in ("version", "url", "sha256")}
        self.assertEqual(found, {key: agent[key] for key in ("version", "url", "sha256")})
        self.assertIn(f"region={AWS['region']}", text)

    def test_its_names_are_the_parameter_s(self) -> None:
        text = self.SCRIPT.read_text(encoding="utf-8")
        stack = (PLATFORM / "infra" / "aws" / "ai-node.tf").read_text(encoding="utf-8")
        for name in ("FOUNDATION_PLATFORM_AI_NODE_ACTIVATION_ID", "FOUNDATION_PLATFORM_AI_NODE_ACTIVATION_CODE"):
            self.assertIn(f"${{{name}:-}}", text)
            self.assertIn(f"{name}=", stack)
        node = AWS["ai_node"]
        self.assertIn(f"--name /{AWS['ci']['ai_node']['parameters']}/{node['activation_parameter']} ", text)

    def test_it_never_prints_the_code(self) -> None:
        text = self.SCRIPT.read_text(encoding="utf-8")
        for line in text.splitlines():
            if "printf" in line or "echo" in line:
                self.assertNotIn("code}", line)
        self.assertIn('-code "${code}" -region "${region}" >/dev/null 2>&1', text)


class ThePatching(unittest.TestCase):
    TEMPLATE = INTELLIGENCE / "infra" / "ai-node" / "templates" / "52perfectory-patching.j2"

    def rendered(self) -> str:
        return jinja2.Template(self.TEMPLATE.read_text(encoding="utf-8"), trim_blocks=True).render(contract=NODE)

    def listed(self, name: str) -> list[str]:
        block = re.search(r"^" + re.escape(name) + r" \{\n(.*?)^\};", self.rendered(), re.MULTILINE | re.DOTALL)
        self.assertIsNotNone(block, name)
        return re.findall(r'^  "([^"]*)";$', block.group(1), re.MULTILINE)

    def held(self, package: str) -> bool:
        # unattended-upgrade's is_pkgname_in_blacklist: re.match of each pattern on the package name.
        return any(re.match(pattern, package) for pattern in self.listed("Unattended-Upgrade::Package-Blacklist"))

    def test_the_playbook_writes_it_after_the_package_s_own_and_apt_reads_it(self) -> None:
        playbook = (ROOT / FIXED["playbook"]).read_text(encoding="utf-8")
        self.assertIn("src: 52perfectory-patching.j2", playbook)
        self.assertIn("dest: /etc/apt/apt.conf.d/52perfectory-patching", playbook)
        self.assertIn("validate: apt-config -c %s dump", playbook)
        self.assertGreater("52perfectory-patching", "50unattended-upgrades")
        rendered = self.rendered()
        for name in ("Unattended-Upgrade::Allowed-Origins", "Unattended-Upgrade::Package-Blacklist"):
            self.assertLess(rendered.index(f"#clear {name};"), rendered.index(f"{name} {{"))

    def test_only_the_security_pockets(self) -> None:
        origins = self.listed("Unattended-Upgrade::Allowed-Origins")
        self.assertEqual(origins, NODE["patching"]["origins"])
        self.assertTrue(origins)
        self.assertFalse([origin for origin in origins if not origin.endswith("security")])

    def test_the_kernel_and_the_nvidia_driver_are_held_as_one_unit(self) -> None:
        # The packages of the unit as the node had them (2026-12-09), and what the driver's next version brings.
        unit = ["linux-generic", "linux-image-generic", "linux-image-6.8.0-155-generic", "linux-modules-6.8.0-155-generic",
                "linux-modules-nvidia-595-open-generic", "linux-modules-nvidia-595-open-6.8.0-155-generic",
                "nvidia-driver-595-open", "nvidia-kernel-common-595", "nvidia-firmware-595-595.112.07",
                "nvidia-utils-595", "libnvidia-compute-595", "libnvidia-gl-595", "xserver-xorg-video-nvidia-595"]
        self.assertEqual([package for package in unit if not self.held(package)], [])
        # Everything else in the security pockets is patched.
        self.assertEqual([package for package in ("openssl", "libc6", "openssh-server", "sudo", "systemd", "libssl3t64")
                          if self.held(package)], [])

    def test_every_pinned_agent_is_held(self) -> None:
        self.assertTrue(NODE["agents"])
        for name in NODE["agents"]:
            self.assertTrue(self.held(name), name)
            self.assertFalse(self.held(name + "-extra"), name)

    def test_nothing_reboots_the_node_on_its_own(self) -> None:
        self.assertIs(NODE["patching"]["automatic_reboot"], False)
        self.assertIn('Unattended-Upgrade::Automatic-Reboot "false";', self.rendered())

    def test_a_pattern_is_a_plain_apt_string(self) -> None:
        for value in NODE["patching"]["held"] + NODE["patching"]["origins"]:
            self.assertNotRegex(value, r'["\\;]', value)


FILES = INTELLIGENCE / "infra" / "ai-node" / "files"
UNIT = NODE["gpu_unit"]


class TheGpuUnit(unittest.TestCase):
    def playbook(self) -> str:
        return (ROOT / FIXED["playbook"]).read_text(encoding="utf-8")

    def test_the_playbook_runs_the_deploy_s_boot_kernel_tool(self) -> None:
        self.assertTrue((FILES / "ai-node-boot-kernel.sh").is_file())
        self.assertTrue(any(FIXED["playbook"].rsplit("/", 1)[0] + "/" == path for path in FIXED["sparse"]))

    def test_the_unit_names_two_kernels_and_one_driver(self) -> None:
        release = r"^\d+\.\d+\.\d+-\d+-[a-z0-9]+$"
        self.assertRegex(UNIT["kernel"], release)
        self.assertRegex(UNIT["fallback_kernel"], release)
        self.assertNotEqual(UNIT["kernel"], UNIT["fallback_kernel"])
        self.assertRegex(UNIT["driver"]["version"], r"^\d+\.\d+\.\d+-")
        self.assertTrue(UNIT["driver"]["package"].startswith("nvidia-driver-"))
        self.assertTrue(UNIT["modules"].startswith("linux-modules-nvidia-"))
        self.assertTrue(UNIT["services"])
        self.assertFalse([service for service in UNIT["services"] if not service.endswith(".service")])

    def test_the_unit_is_what_unattended_upgrades_holds(self) -> None:
        held = NODE["patching"]["held"]
        flavour = UNIT["kernel"].rsplit("-", 1)[1]
        for package in (UNIT["driver"]["package"], f"{UNIT['modules']}-{UNIT['kernel']}",
                        f"{UNIT['modules']}-{flavour}", f"linux-image-{UNIT['kernel']}"):
            self.assertTrue(any(re.match(pattern, package) for pattern in held), package)

    def test_the_steady_state_and_the_move_are_exclusive(self) -> None:
        playbook = self.playbook()
        self.assertIn("when: not (gpu_unit_moves | bool)", playbook)
        self.assertIn("when: gpu_unit_moves | bool", playbook)
        self.assertIn("ansible_kernel != unit.kernel or installed_driver.stdout != unit.driver.version", playbook)

    def test_the_move_refuses_installs_checks_tries_once_and_reboots_last(self) -> None:
        playbook = self.playbook()
        steps = ["gpu-unit-refused-{{ unit.kernel }}-{{ gpu_unit_driver }}",
                 'install, "{{ unit.fallback_kernel }}"',
                 '"{{ unit.driver.package }}={{ unit.driver.version }}"',
                 "\"{{ unit.modules }}-{{ unit.kernel.split('-') | last }}\"",
                 '"{{ unit.modules }}-{{ unit.fallback_kernel }}"',
                 'argv: ["{{ tool }}", check, "{{ item }}"]',
                 'argv: ["{{ tool }}", try, "{{ unit.kernel }}"]',
                 "dest: /var/lib/perfectory-ai-node/gpu-unit-trying",
                 "--on-active=120, --, systemctl, reboot"]
        at = [playbook.index(step) for step in steps]
        self.assertEqual(at, sorted(at))
        # Nothing runs after the reboot is set: the move is the play's last task.
        self.assertEqual([line.strip() for line in playbook.rstrip().splitlines()[-2:]],
                         ["argv: [systemd-run, --unit=perfectory-ai-node-gpu-unit-reboot, --on-active=120, --, "
                          "systemctl, reboot]", "changed_when: true"])

    def test_the_check_runs_at_boot_only_after_a_move(self) -> None:
        unit = (FILES / "perfectory-ai-node-gpu-check.service").read_text(encoding="utf-8")
        self.assertIn("ConditionPathExists=/var/lib/perfectory-ai-node/gpu-unit-trying", unit)
        self.assertIn("ExecStart=/usr/local/sbin/perfectory-ai-node-gpu-check", unit)
        self.assertIn("WantedBy=multi-user.target", unit)
        self.assertIn("dest: /usr/local/sbin/perfectory-ai-node-gpu-check", self.playbook())


CHECK_STUBS = {
    "uname": 'cat "$STUB/uname"\n',
    "nvidia-smi": 'cat "$STUB/gpu" 2>/dev/null\n',
    # is-failed: true for a unit listed in $STUB/failed.
    "systemctl": 'echo "systemctl $*" >> "$STUB/calls"\n'
                 'if [[ "$1" == is-failed ]]; then grep -q -x -F "$3" "$STUB/failed" 2>/dev/null; else exit 0; fi\n',
    "docker": 'if [[ "$*" == *status=restarting* ]]; then cat "$STUB/restarting"; else cat "$STUB/unhealthy"; fi 2>/dev/null\n'
              'true\n',
    "boot-kernel": 'echo "boot-kernel $*" >> "$STUB/calls"\n',
}


@unittest.skipUnless(shutil.which("bash") and os.name == "posix", "the check is bash on the node")
class TheCheckAfterAMove(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.stub = pathlib.Path(self.tmp.name) / "stub"
        self.root = pathlib.Path(self.tmp.name) / "root"
        (self.stub / "bin").mkdir(parents=True)
        for name, body in CHECK_STUBS.items():
            path = self.stub / "bin" / name
            path.write_text("#!/usr/bin/env bash\n" + body, encoding="utf-8")
            path.chmod(path.stat().st_mode | stat.S_IEXEC)
        self.state = self.root / "var/lib/perfectory-ai-node"
        self.state.mkdir(parents=True)
        (self.state / "gpu-unit-trying").write_text(
            "6.8.0-155-generic 595.112.07 6.8.0-151-generic\nlitellm.service\n\nollama.service\n", encoding="utf-8")
        self.write("uname", "6.8.0-155-generic\n")
        self.write("gpu", "595.112.07\n")

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def write(self, name: str, text: str) -> None:
        (self.stub / name).write_text(text, encoding="utf-8")

    def run_check(self) -> subprocess.CompletedProcess:
        env = dict(os.environ, STUB=str(self.stub), AI_NODE_GPU_CHECK_ROOT=str(self.root),
                   AI_NODE_GPU_CHECK_TRIES="1", AI_NODE_GPU_CHECK_WAIT_SECONDS="0",
                   AI_NODE_GPU_CHECK_BOOT_KERNEL=str(self.stub / "bin" / "boot-kernel"),
                   PATH=f"{self.stub / 'bin'}:{os.environ['PATH']}")
        return subprocess.run(["bash", str(FILES / "ai-node-gpu-check.sh")], capture_output=True, text=True, env=env,
                              check=False)

    def calls(self) -> list[str]:
        path = self.stub / "calls"
        return path.read_text(encoding="utf-8").splitlines() if path.exists() else []

    def refusals(self) -> list[str]:
        return sorted(path.name for path in self.state.glob("gpu-unit-refused-*"))

    def test_a_working_gpu_commits_the_new_kernel_once(self) -> None:
        result = self.run_check()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("boot-kernel want 6.8.0-155-generic", self.calls())
        self.assertNotIn("systemctl reboot", self.calls())
        self.assertEqual(self.refusals(), [])
        self.assertFalse((self.state / "gpu-unit-trying").exists())
        self.assertEqual(self.run_check().stdout.strip(), "ai-node-gpu-check: nothing to check")

    def test_a_gpu_that_does_not_read_the_driver_refuses_the_move_and_boots_the_fallback(self) -> None:
        self.write("gpu", "")
        result = self.run_check()
        self.assertEqual(result.returncode, 1)
        self.assertEqual(self.refusals(), ["gpu-unit-refused-6.8.0-155-generic-595.112.07"])
        self.assertIn("systemctl reboot", self.calls())
        self.assertFalse([call for call in self.calls() if call.startswith("boot-kernel")])
        self.assertFalse((self.state / "gpu-unit-trying").exists())

    def test_a_boot_that_is_not_the_new_kernel_refuses_the_move_and_does_not_reboot(self) -> None:
        self.write("uname", "6.8.0-151-generic\n")
        result = self.run_check()
        self.assertEqual(result.returncode, 1)
        self.assertEqual(self.refusals(), ["gpu-unit-refused-6.8.0-155-generic-595.112.07"])
        self.assertEqual(self.calls(), [])

    def test_a_failed_service_or_unhealthy_container_fails_the_check_but_keeps_the_kernel(self) -> None:
        self.write("failed", "ollama.service\n")
        self.write("unhealthy", "foundation-api-1\n")
        result = self.run_check()
        self.assertEqual(result.returncode, 1)
        self.assertIn("ollama.service failed", result.stderr)
        self.assertIn("container foundation-api-1 not healthy", result.stderr)
        self.assertIn("boot-kernel want 6.8.0-155-generic", self.calls())
        self.assertNotIn("systemctl reboot", self.calls())
        self.assertEqual(self.refusals(), [])


if __name__ == "__main__":
    unittest.main()
