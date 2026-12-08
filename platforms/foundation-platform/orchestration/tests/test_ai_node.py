"""The AI node's pieces agree (root ADR-0643): the fixed layer's ci.ai_node, the platform stack's ai_node, the node's own
contract (platforms/intelligence-platform/config/ai-node.contract.json), its playbook and the host's one-off step
that registers it."""

from __future__ import annotations

import json
import pathlib
import re
import unittest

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

    def test_the_owner_s_other_project_is_preserved(self) -> None:
        self.assertIn("/data/icity-*", [entry["path"] for entry in NODE["foreign_data"]])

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

    def test_its_names_are_the_secret_group_s_and_the_parameter_s(self) -> None:
        groups = {group["name"]: group for group in load(PLATFORM / "config" / "runtime-secrets.contract.json")["groups"]}
        group = groups["ai-node-activation"]
        self.assertEqual((group["owner"], group["group"], group["mode"], group["optional"]), ("root", "root", "0600", True))
        text = self.SCRIPT.read_text(encoding="utf-8")
        self.assertIn(group["path"], text)
        stack = (PLATFORM / "infra" / "aws" / "ai-node.tf").read_text(encoding="utf-8")
        for name in group["holds"]:
            self.assertIn(f"^{name}=", text)
            self.assertIn(f"{name}=", stack)

    def test_it_never_prints_the_code(self) -> None:
        text = self.SCRIPT.read_text(encoding="utf-8")
        for line in text.splitlines():
            if "printf" in line or "echo" in line:
                self.assertNotIn("code}", line)
        self.assertIn('-code "${code}" -region "${region}" >/dev/null 2>&1', text)
        self.assertIn('rm -f -- "${env_file}"', text)


if __name__ == "__main__":
    unittest.main()
