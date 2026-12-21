"""The account's Cloudflare tokens as code (contract ci.cloudflare.tokens_reason).

One hand-made token maker in a secret only people read; infra/cloudflare-tokens, applied only with SSO, makes every
other token with the permissions its code names. Its state holds them, so it is encrypted with the people-only key.
"""

from __future__ import annotations

import importlib.util
import unittest

import aws_stack
from test_aws_ci_identity import PLATFORM, ceiling, ci, contract

SCRIPT = PLATFORM.parents[1] / "scripts" / "deploy" / "aws-stack.py"


def script():
    spec = importlib.util.spec_from_file_location("aws_stack_script", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class TheTokenStack(unittest.TestCase):
    def test_only_sso_applies_it_and_its_state_is_the_peoples(self) -> None:
        tokens = ci()["cloudflare"]["tokens"]
        registered = script().stacks(contract())["cloudflare-tokens"]
        self.assertEqual((registered["dir"], registered["applied_by"], registered["unplanned_by_ci"]), (tokens["dir"], "sso", True))
        main = (PLATFORM / tokens["dir"] / "main.tf").read_text(encoding="utf-8")
        self.assertIn("kms_key_id = local.contract.ci.root.sso_secrets_state_key_alias", main)
        self.assertEqual(main.count("enforced = true"), 2)
        # The token maker is read for the run only (ephemeral), never into the state.
        made = aws_stack.stack(PLATFORM / tokens["dir"])
        self.assertNotIn("aws_secretsmanager_secret_version", made.get("data", {}))
        self.assertIn("ephemeral.aws_secretsmanager_secret_version.maker.secret_string", main)
        # The CI may neither read nor write what only people use: the ceiling holds them.
        held = ceiling()["NeverTheRoot"]["resources"]
        for resource in ("arn:aws:secretsmanager:${local.region}:${local.account}:secret:${local.ci.root.sso_only_secret_prefix}*",
                         "${local.state_bucket}/${dirname(local.ci.cloudflare.tokens.state_key)}/*"):
            self.assertIn(resource, held)
        self.assertTrue(tokens["maker_secret_arn"].split(":secret:")[1].startswith(ci()["root"]["sso_only_secret_prefix"]))

    def test_each_secret_is_read_only_by_people_the_purge_s_by_its_task_and_the_purge_token_only_purges_perfectory_io(self) -> None:
        made = aws_stack.stack(PLATFORM / ci()["cloudflare"]["tokens"]["dir"])
        resources = made["resource"]
        deny = {each["sid"]: each for each in made["data"]["aws_iam_policy_document"]["only_people_read"]["statement"]}["OnlyPeopleRead"]
        self.assertEqual((deny["effect"], deny["actions"]), ("Deny", ["secretsmanager:GetSecretValue"]))
        self.assertEqual(deny["condition"], [{"test": "ArnNotLike", "variable": "aws:PrincipalArn", "values": "${local.people}"}])
        self.assertEqual(set(resources["aws_secretsmanager_secret_policy"]), set(resources["aws_secretsmanager_secret"]))
        policies = {name: policy["policy"] for name, policy in resources["aws_secretsmanager_secret_policy"].items()}
        self.assertEqual(policies.pop("photo_purge"), "${data.aws_iam_policy_document.photo_purge_read.json}")
        for policy in policies.values():
            self.assertEqual(policy, "${data.aws_iam_policy_document.only_people_read.json}")
        # The purge token's secret: people and the listing API's execution role, which injects it, and no other.
        (purge_read,) = made["data"]["aws_iam_policy_document"]["photo_purge_read"]["statement"]
        self.assertEqual((purge_read["effect"], purge_read["actions"]), ("Deny", ["secretsmanager:GetSecretValue"]))
        self.assertEqual(purge_read["condition"][0]["values"], '${concat(local.people, ["arn:aws:iam::${local.account}:role/${local.contract.listing_api.task.execution_role}"])}')
        (purge,) = resources["cloudflare_account_token"]["photo_purge"]["policies"]
        self.assertEqual(purge["permission_groups"], [{"id": '${one(local.groups.zone["Cache Purge"])}'}])
        self.assertEqual(purge["resources"], '${jsonencode({ (local.zone["perfectory.io"]) = "*" })}')
        self.assertEqual(set(ci()["cloudflare"]["zones"]), {"perfectory.io", "gongzzang.app"})
        # The edge apply token reaches gongzzang.app's zone for its DNS record and mail, nothing account-wide beyond
        # what it held but the mail's destination addresses.
        edge = resources["cloudflare_account_token"]["edge_apply"]["policies"]
        # gongzzang.com's zone joins the product's policy only once it is a contract zone (launch day, gongzzang_app.mail).
        self.assertEqual([policy["resources"] for policy in edge][2],
                         '${jsonencode({ for name in ["gongzzang.app", local.contract.gongzzang_app.mail.zone] : local.zone[name] => "*" if contains(keys(local.zone), name) })}')
        self.assertIn('"DNS Write", "Email Routing Rules Write"', edge[2]["permission_groups"])
        # Each policy's groups from its own scope: an account's groups for the account, a zone's for a zone.
        self.assertEqual(["local.groups.zone[name]" in edge[0]["permission_groups"], "local.groups.account[name]" in edge[1]["permission_groups"],
                          "local.groups.zone[name]" in edge[2]["permission_groups"]], [True, True, True])
        # A branch's plan token (aws-plan.yml's edge job): what the data sources read, and the edge states' bucket alone;
        # never an account group (Workers R2 Storage Read reads every bucket's objects).
        zones, state = resources["cloudflare_account_token"]["edge_plan"]["policies"]
        self.assertEqual((zones["permission_groups"], zones["resources"]),
                         ('${[for name in ["Zone Read", "DNS Read"] : { id = one(local.groups.zone[name]) }]}', '${jsonencode({ for name, zone in local.zone : zone => "*" })}'))
        self.assertEqual((state["permission_groups"], state["resources"]), ([{"id": '${one(local.groups.bucket["Workers R2 Storage Bucket Item Read"])}'}],
                         '${jsonencode({ "com.cloudflare.edge.r2.bucket.${local.edge.account_id}_default_${local.edge.state_bucket}" = "*" })}'))

    def test_the_tokens_made_by_hand_are_imported_as_they_were_and_never_replaced(self) -> None:
        stack = PLATFORM / ci()["cloudflare"]["tokens"]["dir"]
        tokens = aws_stack.stack(stack)["resource"]["cloudflare_account_token"]
        # A replaced token is a new value its holder (a GitHub secret, a runtime's secret) does not have.
        for name in ("edge_apply", "imported"):
            self.assertEqual(tokens[name]["lifecycle"], [{"prevent_destroy": True}], name)
        imported = (stack / "imported.tf").read_text(encoding="utf-8")
        # Never the maker itself, nor a token kept by name above.
        for name in ("perfectory-token-maker", "perfectory-ci-edge-apply", "foundation-platform-edge-cache-writer-prod"):
            self.assertNotIn(f'"{name}" = {{', imported, name)
        self.assertIn('"perfectory-ci-tofu-state" = {', imported)


if __name__ == "__main__":
    unittest.main()
