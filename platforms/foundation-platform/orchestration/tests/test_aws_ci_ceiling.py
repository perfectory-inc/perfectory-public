"""The ceiling's decisions, request by request (infra/aws-ci-root boundaries.tf; W130c).

The ceiling is one managed policy of at most 6,144 characters, so it says each refusal once: a resource that another
statement already holds (an IAM write outside the managed names, an alias through its key) is not named twice. These
tests hold what it decides, not how it is written: for a CI role, every change to what the fixed layer keeps is refused
and every read and use it is for stays open, and what the stacks may change stays open.

`decide` evaluates the Deny statements of a document as IAM does for a permissions boundary whose one Allow is `*`
(the IAM user guide, policy evaluation logic: an explicit deny wins; Action/NotAction and Resource/NotResource match
with case-insensitive wildcards; a condition operator without IfExists is false on a missing key, but the negated
string and ARN operators, which are true on it). A request a service checks on several resources (a KMS alias change,
on the alias and its key) is refused when any of them is.
"""

from __future__ import annotations

import fnmatch
import re
import unittest

from aws_stack import body, stack, statements
from test_aws_ci_identity import CI_STACK, ROOT_STACK, ceiling, ci, contract, resolve

ACCOUNT = contract()["account"]["id"]
REGION = contract()["region"]
# What the fixed layer's own resources' attributes resolve to (their ids are AWS's, the forms are theirs).
MADE = {
    "${aws_kms_key.edge_state.arn}": f"arn:aws:kms:{REGION}:{ACCOUNT}:key/00000000-0000-0000-0000-00000000edge",
    "${aws_kms_key.mail_state.arn}": f"arn:aws:kms:{REGION}:{ACCOUNT}:key/00000000-0000-0000-0000-00000000mail",
    "${aws_secretsmanager_secret.canary_r2.arn}": f"arn:aws:secretsmanager:{REGION}:{ACCOUNT}:secret:{ci()['canary']['secret']}-AbCdEf",
}


def values(value: object) -> list[str]:
    """A statement's list as the policy says it: a literal list, one reference, or concat of a reference and a list."""
    if isinstance(value, list):
        return [item for each in value for item in values(each)]
    text = str(value)
    if text in MADE:
        return [MADE[text]]
    joined = re.fullmatch(r"\$\{concat\(local\.ci\.sharing, \[(.*)\]\)\}", text, re.DOTALL)
    if joined:
        return [*ci()["sharing"], *re.findall(r'"([^"]+)"', joined.group(1))]
    if text == "${local.ci.sharing}":
        return list(ci()["sharing"])
    if text == "${local.identity_writes}":
        return values(_identity_writes())
    joined = re.fullmatch(r"\$\{concat\(\[(.*)\], local\.managed_iam\)\}", text, re.DOTALL)
    if joined:
        return [*values([f"${{{name.strip()}}}" for name in joined.group(1).split(",")]), *_managed_iam()]
    text = re.sub(r"\$\{dirname\(([^)]+)\)\}", lambda match: resolve(f"${{{match.group(1)}}}", ROOT_STACK).rsplit("/", 1)[0], text)
    return [resolve(text, ROOT_STACK)]


def _managed_iam() -> list[str]:
    """local.managed_iam: each managed name in the role, policy and instance-profile forms main.tf writes."""
    main = (ROOT_STACK / "main.tf").read_text(encoding="utf-8")
    forms = re.findall(r'"((?:role|policy|instance-profile)/\$\{name\}[^"]*)"', main.split("managed_iam", 1)[1].split("\n", 1)[0])
    assert forms, "main.tf managed_iam"
    return [f"arn:aws:iam::{ACCOUNT}:{form.replace('${name}', name)}" for name in ci()["managed_names"] for form in forms]


def _identity_writes() -> list[str]:
    return stack(ROOT_STACK)["locals"]["identity_writes"]


def normalized(document: str = "ceiling", only: str | None = None) -> list[dict]:
    """A policy document's Deny statements from its source, in IAM's terms."""
    found = []
    for sid, statement in statements(f"data.aws_iam_policy_document.{document}", ROOT_STACK).items():
        if statement.get("effect", "Allow") != "Deny" or only not in (None, sid):
            continue
        found.append({
            "Action": values(statement["actions"]) if "actions" in statement else None,
            "NotAction": values(statement["not_actions"]) if "not_actions" in statement else None,
            "Resource": values(statement["resources"]) if "resources" in statement else None,
            "NotResource": values(statement["not_resources"]) if "not_resources" in statement else None,
            "Condition": [(each["test"], values(each["variable"])[0], values(each["values"])) for each in statement.get("condition", [])],
        })
    return found


def from_json(document: dict) -> list[dict]:
    """The same from a rendered policy document (as IAM holds it)."""
    def listed(value: object) -> list[str] | None:
        return None if value is None else (value if isinstance(value, list) else [value])
    found = []
    for statement in document["Statement"]:
        if statement["Effect"] != "Deny":
            continue
        conditions = [(test, variable, listed(wanted)) for test, keys in statement.get("Condition", {}).items() for variable, wanted in keys.items()]
        found.append({"Action": listed(statement.get("Action")), "NotAction": listed(statement.get("NotAction")),
                      "Resource": listed(statement.get("Resource")), "NotResource": listed(statement.get("NotResource")),
                      "Condition": conditions})
    return found


def _matches(value: str, patterns: list[str], case: bool) -> bool:
    return any(fnmatch.fnmatchcase(value.lower() if not case else value, pattern.lower() if not case else pattern) for pattern in patterns)


def _condition(test: str, variable: str, wanted: list[str], context: dict[str, str]) -> bool:
    if variable not in context:
        # Negated operators and ...IfExists are true on a missing key; the rest are false.
        return test.endswith("IfExists") or test.startswith(("StringNot", "ArnNot"))
    actual = context[variable]
    # A request of one value: ForAnyValue asks what the plain operator does.
    operator = test.removesuffix("IfExists").removeprefix("ForAnyValue:")
    if operator in ("ArnEquals", "ArnLike", "StringLike"):
        return _matches(actual, wanted, True)
    if operator in ("ArnNotEquals", "ArnNotLike", "StringNotLike"):
        return not _matches(actual, wanted, True)
    if operator == "StringEquals":
        return actual in wanted
    if operator == "StringNotEquals":
        return actual not in wanted
    if operator == "Bool":
        return actual.lower() in [each.lower() for each in wanted]
    raise AssertionError(f"no evaluation of {test}")


def refused(statements: list[dict], action: str, resources: list[str], context: dict[str, str]) -> bool:
    for resource in resources:
        for statement in statements:
            acts = _matches(action, statement["Action"], False) if statement["Action"] is not None else not _matches(action, statement["NotAction"], False)
            on = _matches(resource, statement["Resource"], True) if statement["Resource"] is not None else not _matches(resource, statement["NotResource"], True)
            if acts and on and all(_condition(test, variable, wanted, context) for test, variable, wanted in statement["Condition"]):
                return True
    return False


def _actions(value: object) -> list[str]:
    named = re.fullmatch(r"\$\{local\.([a-z_]+)\}", value) if isinstance(value, str) else None
    return stack(ROOT_STACK)["locals"][named.group(1)] if named else values(value)


def cancelled(grants: dict[str, dict], denies: dict[str, dict]) -> list[str]:
    """The granted actions a Deny refuses on every resource and with no condition: an explicit deny wins, so a grant
    of one never works. A Deny on some resources is `refused`'s, request by request."""
    whole = [action for deny in denies.values() if deny.get("effect") == "Deny" and deny.get("resources") == ["*"]
             and not deny.get("condition") and "actions" in deny for action in _actions(deny["actions"])]
    return [f"{sid}: {action}" for sid, grant in grants.items() if grant.get("effect", "Allow") == "Allow"
            for action in grant.get("actions", []) if _matches(action, whole, False)]


def arn(service: str, tail: str, region: str = "") -> str:
    return f"arn:aws:{service}:{region}:{ACCOUNT if service != 's3' else ''}:{tail}" if service != "s3" else f"arn:aws:s3:::{tail}"


def matrix() -> list[tuple[str, list[str], dict[str, str], bool]]:
    """(action, resources, context, refused) for a CI role (the Cloudflare role, a plain one) unless the context says."""
    smtp = contract()["identity"]["smtp"]
    bucket = f"arn:aws:s3:::{contract()['state']['bucket']}"
    role = arn("iam", f"role{ci()['path']}{ci()['cloudflare']['role']}")
    pipeline = arn("iam", f"role{ci()['root']['path']}{ci()['iam']['role']}")
    as_ci = {"aws:PrincipalArn": role}
    root_role, root_policy = pipeline, arn("iam", f"policy{ci()['root']['path']}{ci()['ceiling']}")
    boundary = arn("iam", f"policy{ci()['path']}{ci()['boundary']}")
    oidc = arn("iam", f"oidc-provider/{ci()['oidc']['issuer']}")
    user = arn("iam", f"user/{smtp['user_name']}")
    edge_key, mail_key = MADE["${aws_kms_key.edge_state.arn}"], MADE["${aws_kms_key.mail_state.arn}"]
    edge_alias = arn("kms", ci()["cloudflare"]["state_key_alias"], REGION)
    mail_alias = arn("kms", smtp["state_key_alias"], REGION)
    canary = MADE["${aws_secretsmanager_secret.canary_r2.arn}"]
    mail_secret = arn("secretsmanager", f"secret:{smtp['secret']}-AbCdEf", REGION)
    root_state = f"{bucket}/{ci()['root']['state_key']}"
    mail_state = f"{bucket}/{smtp['state_key']}"
    rows: list[tuple[str, list[str], dict[str, str], bool]] = []
    held = {
        root_role: ["iam:UpdateAssumeRolePolicy", "iam:PutRolePolicy", "iam:AttachRolePolicy", "iam:DeleteRole", "iam:TagRole", "iam:PassRole", "sts:AssumeRole"],
        root_policy: ["iam:CreatePolicyVersion", "iam:SetDefaultPolicyVersion", "iam:DeletePolicy", "iam:TagPolicy"],
        boundary: ["iam:CreatePolicyVersion", "iam:SetDefaultPolicyVersion", "iam:DeletePolicyVersion", "iam:DeletePolicy", "iam:TagPolicy"],
        oidc: ["iam:UpdateOpenIDConnectProviderThumbprint", "iam:AddClientIDToOpenIDConnectProvider", "iam:RemoveClientIDFromOpenIDConnectProvider",
               "iam:DeleteOpenIDConnectProvider", "iam:TagOpenIDConnectProvider"],
        user: ["iam:CreateAccessKey", "iam:UpdateAccessKey", "iam:DeleteAccessKey", "iam:PutUserPolicy", "iam:AttachUserPolicy", "iam:DeleteUser",
               "iam:CreateLoginProfile", "iam:UpdateLoginProfile", "iam:TagUser", "iam:PutUserPermissionsBoundary", "iam:CreateServiceSpecificCredential"],
        edge_key: ["kms:PutKeyPolicy", "kms:ScheduleKeyDeletion", "kms:DisableKey", "kms:CreateGrant", "kms:ReEncryptFrom", "kms:TagResource"],
        mail_key: ["kms:PutKeyPolicy", "kms:ScheduleKeyDeletion", "kms:DisableKey", "kms:CreateGrant", "kms:TagResource"],
        canary: ["secretsmanager:PutSecretValue", "secretsmanager:UpdateSecret", "secretsmanager:DeleteSecret", "secretsmanager:PutResourcePolicy",
                 "secretsmanager:DeleteResourcePolicy", "secretsmanager:TagResource"],
        mail_secret: ["secretsmanager:GetSecretValue", "secretsmanager:PutSecretValue", "secretsmanager:UpdateSecret", "secretsmanager:DeleteSecret",
                      "secretsmanager:PutResourcePolicy", "secretsmanager:TagResource"],
        root_state: ["s3:PutObject", "s3:DeleteObject"],
        mail_state: ["s3:PutObject", "s3:DeleteObject"],
    }
    for resource, actions in held.items():
        rows += [(action, [resource], as_ci, True) for action in actions]
    # An alias changes only with its key (KMS checks both).
    for alias, key in ((edge_alias, edge_key), (mail_alias, mail_key)):
        rows += [("kms:DeleteAlias", [alias, key], as_ci, True), ("kms:UpdateAlias", [alias, key], as_ci, True)]
    # The reads and uses the layer's things are for.
    rows += [("iam:GetRole", [root_role], as_ci, False), ("iam:GetPolicyVersion", [root_policy], as_ci, False),
             ("iam:GetOpenIDConnectProvider", [oidc], as_ci, False), ("iam:GetUser", [user], as_ci, False),
             ("kms:Decrypt", [edge_key], as_ci, False), ("kms:GenerateDataKey", [edge_key], as_ci, False), ("kms:DescribeKey", [mail_key], as_ci, False),
             ("secretsmanager:GetSecretValue", [canary], as_ci, False), ("secretsmanager:DescribeSecret", [mail_secret], as_ci, False),
             ("s3:GetObject", [root_state], as_ci, False), ("s3:GetObject", [mail_state], as_ci, False)]
    # The account's switch for the roles' own tokens (role-tokens.tf): neither turned off nor on.
    rows += [(f"iam:{verb}OutboundWebIdentityFederation", ["*"], as_ci, True) for verb in ("Disable", "Enable")]
    # Anywhere: users, keys, trusts, the organization, sharing; boundaries lifted.
    rows += [(action, ["*"], as_ci, True) for action in ("iam:CreateUser", "iam:CreateAccessKey", "iam:UpdateAssumeRolePolicy", "account:PutAlternateContact",
                                                          "organizations:LeaveOrganization", "iam:DeleteRolePermissionsBoundary", *ci()["sharing"])]
    # A function opens to CloudFront alone, at an address that takes signed calls.
    function = arn("lambda", "function:synthetic", REGION)
    rows += [("lambda:AddPermission", [function], {**as_ci, "lambda:Principal": who}, refuse)
             for who, refuse in (("cloudfront.amazonaws.com", False), ("*", True), ("999999999999", True), ("events.amazonaws.com", True))]
    rows += [("lambda:CreateFunctionUrlConfig", [function], {**as_ci, "lambda:FunctionUrlAuthType": auth}, refuse)
             for auth, refuse in (("AWS_IAM", False), ("NONE", True))]
    rows += [("lambda:AddPermission", [function], as_ci, True), ("lambda:CreateFunctionUrlConfig", [function], as_ci, True),
             ("lambda:UpdateFunctionUrlConfig", [function], {**as_ci, "lambda:FunctionUrlAuthType": "AWS_IAM"}, True)]
    # What the stacks may change stays open: a managed role under the workload boundary, a stack's state, its key.
    managed = arn("iam", f"role/{ci()['managed_names'][0]}-synthetic")
    with_boundary = {**as_ci, "iam:PermissionsBoundary": boundary}
    rows += [("iam:CreateRole", [managed], with_boundary, False), ("iam:PutRolePolicy", [managed], with_boundary, False),
             ("iam:CreateRole", [managed], as_ci, True),
             ("s3:PutObject", [f"{bucket}/{contract()['state']['key']}"], as_ci, False),
             ("kms:ScheduleKeyDeletion", [arn("kms", "key/00000000-0000-0000-0000-000000000099", REGION)], as_ci, False)]
    # The CI's own policies: the IAM pipeline role alone.
    ci_policy = arn("iam", f"policy{ci()['path']}synthetic")
    rows += [("iam:CreatePolicyVersion", [ci_policy], as_ci, True), ("iam:CreatePolicyVersion", [ci_policy], {"aws:PrincipalArn": pipeline}, False)]
    return rows


class TheCeilingsDecisions(unittest.TestCase):
    def test_every_change_to_the_fixed_layer_is_refused_and_its_uses_stay_open(self) -> None:
        # The guard every CI role carries beside the ceiling says whom a function opens to.
        statements = [*normalized(), *normalized("ai_node_guard", "FunctionsOpenToCloudFrontAlone")]
        for action, resources, context, expected in matrix():
            with self.subTest(action=action, resource=resources[0]):
                self.assertEqual(refused(statements, action, resources, context), expected)

    def test_no_role_the_stacks_make_opens_a_function(self) -> None:
        sharing = statements("data.aws_iam_policy_document.workload_boundary", ROOT_STACK)["NoSharing"]
        self.assertEqual((sharing["effect"], sharing["resources"], sharing.get("condition")), ("Deny", ["*"], None))
        self.assertLessEqual({"lambda:AddPermission", "lambda:CreateFunctionUrlConfig", "lambda:UpdateFunctionUrlConfig"}, set(values(sharing["actions"])))

    def test_no_ci_role_is_granted_a_call_the_fixed_layer_refuses_outright(self) -> None:
        # Such a grant plans green on every branch and fails first on main's apply: 2026-12-22, the edge role's
        # ssm:GetParametersByPath, under the guard every CI role carries.
        denies = {**ceiling(), **statements("data.aws_iam_policy_document.ai_node_guard", ROOT_STACK)}
        documents = stack(CI_STACK)["data"]["aws_iam_policy_document"]
        self.assertIn("cloudflare", documents)
        for name in documents:
            grants = statements(f"data.aws_iam_policy_document.{name}", CI_STACK)
            self.assertEqual(cancelled(grants, denies), [], name)
        self.assertEqual(cancelled({"Read": {"actions": ["ssm:GetParametersByPath", "ssm:GetParameter"]}}, denies),
                         ["Read: ssm:GetParametersByPath"])

    def test_no_merged_change_deletes_for_good_what_the_data_lives_in(self) -> None:
        # keep.tf: `keep` in the guard every CI role carries, `keep_workloads` in the boundary every role of the stacks
        # carries, so a role a change makes for the deleting is refused as the pipeline is.
        for whole, part in (("ai_node_guard", "keep"), ("workload_boundary", "keep_workloads")):
            self.assertEqual(body(f"data.aws_iam_policy_document.{whole}", ROOT_STACK)["source_policy_documents"],
                             [f"${{data.aws_iam_policy_document.{part}.json}}"])
        project, tag = contract()["tags"]["project"], f"aws:ResourceTag/{ci()['root']['keep_tag']}"
        database = arn("rds", f"db:{contract()['database']['identifier']}", REGION)
        renamed, copied = arn("rds", f"db:{project}-restored-x", REGION), arn("rds", "snapshot:synthetic", REGION)
        before_an_apply = arn("rds", "snapshot:synthetic-pre-apply-0123456789ab-209901010000", REGION)
        key, secret = arn("kms", "key/00000000-0000-0000-0000-000000000099", REGION), arn("secretsmanager", "secret:synthetic-AbCdEf", REGION)
        masterkey = arn("secretsmanager", f"secret:{contract()['identity']['secrets']['masterkey']}-AbCdEf", REGION)
        buckets = [f"arn:aws:s3:::{contract()['member_api']['contact_keys']['bucket']}", f"arn:aws:s3:::{contract()['customer_photos']['copy_bucket']}"]
        papers = f"arn:aws:s3:::{contract()['member_api']['papers']['bucket']}"
        kept, forced = {tag: "true"}, {"secretsmanager:ForceDeleteWithoutRecovery": "true"}
        backup = arn("iam", f"role/{project}-backup")
        pipeline = [
            ("rds:DeleteDBInstance", database, kept, True), ("rds:DeleteDBInstance", renamed, {}, True),
            ("rds:DeleteDBInstanceAutomatedBackup", arn("rds", "auto-backup:ab-synthetic", REGION), {}, True),
            ("rds:DeleteDBSnapshot", copied, {}, True), ("rds:DeleteDBSnapshot", before_an_apply, kept, False),
            ("rds:RemoveTagsFromResource", database, {**kept, "aws:TagKeys": ci()["root"]["keep_tag"]}, True),
            ("rds:AddTagsToResource", database, {**kept, "aws:TagKeys": ci()["root"]["keep_tag"]}, True),
            # The first tagging, another tag, a change of size and a parameter group stay the pipeline's.
            ("rds:AddTagsToResource", database, {"aws:TagKeys": ci()["root"]["keep_tag"]}, False),
            ("rds:AddTagsToResource", database, {**kept, "aws:TagKeys": "deployer"}, False),
            ("rds:ModifyDBInstance", database, kept, False), ("rds:DeleteDBParameterGroup", arn("rds", "pg:synthetic", REGION), {}, False),
            ("iam:DeleteRole", backup, {}, True), ("secretsmanager:PutSecretValue", masterkey, {}, True),
            ("s3:PutLifecycleConfiguration", papers, {}, False),
        ]
        workload = [
            ("rds:DeleteDBInstance", database, kept, True), ("rds:DeleteDBInstance", renamed, kept, True), ("rds:DeleteDBInstance", renamed, {}, False),
            ("rds:ModifyDBInstance", database, kept, True), ("rds:RemoveTagsFromResource", database, kept, True), ("rds:DeleteDBSnapshot", copied, kept, True),
            ("rds:DeleteDBInstance", renamed, {**kept, "aws:PrincipalArn": backup}, False),
            # The erasure run ends a member's key; its old version goes by the bucket's own rule.
            ("s3:DeleteObject", f"{buckets[0]}/synthetic", {}, False), ("s3:DeleteObjectVersion", f"{buckets[0]}/synthetic", {}, True),
        ]
        both = [("kms:ScheduleKeyDeletion", key, {}, True), ("secretsmanager:DeleteSecret", secret, forced, True), ("secretsmanager:DeleteSecret", secret, {}, False),
                *((action, bucket, {}, True) for bucket in buckets for action in ("s3:PutLifecycleConfiguration", "s3:PutBucketVersioning", "s3:DeleteBucket")),
                *((action, papers, {}, True) for action in ("s3:DeleteBucket", "s3:PutBucketPublicAccessBlock", "s3:PutBucketVersioning")),
                # A paper painted, erased or left behind goes.
                ("s3:DeleteObject", f"{papers}/papers/synthetic", {}, False)]
        for document, rows in (("keep", pipeline + both), ("keep_workloads", workload + both)):
            denied = normalized(document)
            for action, resource, context, expected in rows:
                with self.subTest(document=document, action=action, resource=resource, context=context):
                    self.assertEqual(refused(denied, action, [resource], context), expected)


if __name__ == "__main__":
    unittest.main()
