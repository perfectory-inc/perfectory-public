"""Every service the apply role writes may also tag what it makes (infra/aws-ci apply.tf).

The stacks tag every resource (the provider's default_tags), and a service authorizes a tag as an action of its own, so
a grant of a service's writes without its tag action fails the first apply that makes one of its resources: on
2026-12-15 the by-PNU shadow's API Gateway stage was refused apigateway:TagResource (the grant named only the HTTP
verbs) and the platform's apply stopped there.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

import aws_stack
from aws_stack import statements

PLATFORM = Path(__file__).resolve().parents[2]
CI_STACK = PLATFORM / "infra" / "aws-ci"
# A service whose resources carry no tags, or whose tags another service writes.
UNTAGGED = {
    "backup-storage": "the vault's storage; the vault is tagged through backup",
    "compute-optimizer": "an account enrollment, no resource",
    "iam": "held by the ceiling and the boundary, tested in test_aws_ci_identity",
    "kms": "a key is tagged as it is made (MakeKeysOnlyWithTheProjectsTag)",
    "ses": "receipt rules and their sets carry no tags; the mail domains are infra/aws-ci cloudflare.tf's",
    "sts": "sessions",
}
TAG_ACTION = re.compile(r"^[a-z0-9-]+:(\*|Tag\*?|TagResource|AddTagsToCertificate|AddTagsToResource|ChangeTagsForResource|CreateOrUpdateTags|CreateTags|PutBucketTagging|TagLogGroup|TagQueue|TagRole)$")
READ = re.compile(r"^[a-z0-9-]+:(BatchGet|Describe|Get|List|Validate|View)")


class EveryWrittenServiceTags(unittest.TestCase):
    def test_each_service_the_apply_role_writes_has_its_tag_action(self) -> None:
        granted: dict[str, set[str]] = {}
        for address, _ in aws_stack.blocks(CI_STACK):
            if not address.startswith("data.aws_iam_policy_document.apply"):
                continue
            for statement in statements(address, CI_STACK).values():
                if statement.get("effect", "Allow") != "Allow":
                    continue
                for action in statement.get("actions", []):
                    granted.setdefault(action.split(":")[0], set()).add(action)
        writes = {service for service, actions in granted.items() if any(not READ.match(action) for action in actions)}
        self.assertIn("backup", writes)
        for service in sorted(writes - set(UNTAGGED)):
            self.assertTrue(any(TAG_ACTION.match(action) for action in granted[service]), f"{service}: {sorted(granted[service])}")


if __name__ == "__main__":
    unittest.main()
