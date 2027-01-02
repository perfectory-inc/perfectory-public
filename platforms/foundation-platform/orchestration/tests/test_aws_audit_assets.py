"""The audit chain's AWS assets (orchestration/foundation_dagster/audit.py): what a CloudTrail record and a
GitHub event become, that the platform's own work is left out, and that a digest the witness could not sign stays
pending.

What failing this prevents: a chain that records every ENI an AWS service attached (noise that hides a
person's change), a person's change left out because their role has no path, the request parameters of a call (which
can carry a value nobody should keep) written into a record that cannot forget, and a digest marked witnessed whose
signature failed. Synthetic identities only (99999).
"""

import datetime
import hashlib
import json
import pathlib
import re
import tempfile
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[1].parent
from foundation_dagster import audit  # noqa: E402
from foundation_dagster import collect_lane  # noqa: E402

CONTRACT = collect_lane.contract()
CI_PATHS = {CONTRACT["ci"]["path"], CONTRACT["ci"]["root"]["path"]}
ACCESS = set(CONTRACT["audit"]["cloudtrail"]["access_events"])
ACCOUNT = "999999999999"


def role_session(role_path, role, session, **extra):
    return {"type": "AssumedRole", "arn": f"arn:aws:sts::{ACCOUNT}:assumed-role/{role}/{session}", "accountId": ACCOUNT,
            "sessionContext": {"sessionIssuer": {"type": "Role", "arn": f"arn:aws:iam::{ACCOUNT}:role{role_path}{role}",
                                                 "userName": role}}, **extra}


def record(identity, name="PutRolePolicy", **extra):
    return {"eventID": "99999999-0000-0000-0000-000000000001", "eventTime": "2026-12-08T00:00:00Z",
            "eventSource": "iam.amazonaws.com", "eventName": name, "awsRegion": "us-east-1", "readOnly": False,
            "userIdentity": identity, "requestParameters": {"policyDocument": "synthetic-secret"}, **extra}


class WhatCloudTrailBecomes(unittest.TestCase):
    def kept(self, identity, **extra):
        return audit.cloudtrail_event(record(identity, **extra), [{"ResourceName": "synthetic-role"}], CI_PATHS, ACCESS,
                                      audit.workload_roles(CONTRACT))

    def test_a_person_through_sso_is_named_by_the_identity_store_and_nothing_of_the_request_is_kept(self):
        event = self.kept(role_session("/aws-reserved/sso.amazonaws.com/ap-northeast-2/", "AWSReservedSSO_Admin_9999",
                                       "synthetic", onBehalfOf={"userId": "99999999-9999"}))
        self.assertEqual((event["actor_external"], event["actor_kind"]), ("aws-sso:99999999-9999", "unlinked"))
        self.assertEqual((event["source"], event["action"], event["source_event_id"]),
                         ("aws", "aws.change", "cloudtrail:99999999-0000-0000-0000-000000000001"))
        self.assertEqual(event["object_id"], "synthetic-role")
        self.assertNotIn("synthetic-secret", json.dumps(event))

    def test_ci_and_the_organizations_access_role_are_kept_by_role_and_session(self):
        ci = self.kept(role_session(CONTRACT["ci"]["path"], "perfectory-ci-apply", "aws-apply-99999"))
        self.assertEqual((ci["actor_external"], ci["actor_kind"]), ("aws-role:perfectory-ci-apply/aws-apply-99999", "service"))
        root_layer = self.kept(role_session(CONTRACT["ci"]["root"]["path"], "perfectory-ci-iam", "iam-99999"))
        self.assertEqual(root_layer["actor_kind"], "service")
        organization = self.kept(role_session("/", "OrganizationAccountAccessRole", "synthetic"))
        self.assertEqual(organization["actor_external"], "aws-role:OrganizationAccountAccessRole/synthetic")
        self.assertEqual(self.kept({"type": "Root", "accountId": ACCOUNT})["actor_external"], f"aws-root:{ACCOUNT}")
        self.assertEqual(self.kept({"type": "IAMUser", "userName": "synthetic"})["actor_external"], "aws-user:synthetic")

    def test_services_run_roles_reads_and_sign_ins_are_left_out(self):
        self.assertIsNone(self.kept({"type": "AWSService", "invokedBy": "ecs.amazonaws.com"}))
        self.assertIsNone(self.kept(role_session(CONTRACT["ecs"]["run_role_path"], "perfectory-platform-collect", "run")))
        self.assertIsNone(self.kept(role_session("/", "perfectory-platform-dagster", "task")))
        self.assertIsNone(self.kept(role_session("/aws-service-role/ecs.amazonaws.com/", "AWSServiceRoleForECS", "ecs")))
        self.assertIsNone(self.kept(role_session("/", "OrganizationAccountAccessRole", "s"), readOnly=True))
        self.assertIsNone(self.kept({"type": "Root", "accountId": ACCOUNT}, name="ConsoleLogin"))

    def test_every_name_fits_the_shapes_the_migration_accepts(self):
        shape = re.compile(r"^(aws-sso:[0-9a-f-]{10,64}|aws-role:[A-Za-z0-9+=,.@_-]{1,64}/[A-Za-z0-9+=,.@_-]{2,64}"
                           r"|aws-user:[A-Za-z0-9+=,.@_-]{1,64}|aws-root:[0-9]{12})$")
        for identity in (role_session("/", "synthetic", "x"), {"type": "FederatedUser", "principalId": "9999:a b/c"},
                         {"type": "WebIdentityUser", "principalId": "x" * 200}, {"type": "IAMUser", "userName": "s y"}):
            self.assertRegex(self.kept(identity)["actor_external"], shape)

    def test_a_role_nobody_declared_is_kept_not_dropped(self):
        # Fail closed: a person who made a role and assumed it is still in the chain.
        event = self.kept(role_session("/", "synthetic-new-role", "synthetic"))
        self.assertEqual((event["actor_external"], event["actor_kind"]), ("aws-role:synthetic-new-role/synthetic", "unlinked"))
        self.assertEqual(self.kept(role_session("/synthetic/", "perfectory-platform-x", "s"))["actor_kind"], "unlinked")

    def test_a_refused_call_is_refused_and_a_failed_one_failed(self):
        who = role_session("/", "OrganizationAccountAccessRole", "synthetic")
        refused = self.kept(who, errorCode="AccessDenied", errorMessage="value synthetic-secret is not allowed")
        self.assertEqual((refused["result"], refused["error"]), ("refused", "AccessDenied"))
        self.assertNotIn("synthetic-secret", json.dumps(refused))
        self.assertEqual(self.kept(who, errorCode="NoSuchEntity")["result"], "failed")
        self.assertEqual(self.kept(who)["result"], "succeeded")

    def test_the_actor_shapes_are_the_ones_the_migration_accepts(self):
        migration = next((PLATFORM / "migrations").glob("*_the_audit_chain_takes_aws_s_record_of_changes_*.sql"))
        text = migration.read_text(encoding="utf-8")
        for shape in ("aws-sso:[0-9a-f-]{10,64}", "aws-role:[A-Za-z0-9+=,.@_-]{1,64}/[A-Za-z0-9+=,.@_-]{2,64}",
                      "aws-user:[A-Za-z0-9+=,.@_-]{1,64}", "aws-root:[0-9]{12}"):
            self.assertIn(shape, text)


class WhatGithubsEventsBecome(unittest.TestCase):
    def test_a_merged_pull_request_is_one_github_event_of_its_change(self):
        [event] = audit.github_events("github/pull_request/99999.json", {
            "kind": "pull_request", "number": 99999, "title": "synthetic", "author": {"id": 99999, "login": "s"},
            "merged_at": "2026-12-08T00:00:00Z", "merged_by": {"id": 99998, "login": "m"},
            "merge_commit_sha": "9" * 40, "base": "main", "url": "https://example.invalid/99999"})
        self.assertEqual((event["source"], event["source_event_id"], event["action"], event["actor_external"]),
                         ("github", "pr:99999:merged", "github.pull_request_merged", "github:99998"))
        self.assertEqual(event["pull_request"], 99999)

    def test_a_deploy_names_each_pull_request_it_shipped(self):
        events = audit.github_events("github/deploy/99999-1.json", {
            "kind": "deploy", "workflow": "aws-apply", "run_id": 99999, "run_attempt": 1, "head_sha": "9" * 40,
            "conclusion": "success", "started_at": "2026-12-08T00:00:00Z", "finished_at": "2026-12-08T00:10:00Z",
            "event": "push", "actor": {"id": 99999, "login": "s"}, "url": "https://example.invalid/run",
            "since_sha": "8" * 40, "shipped": [99990, 99991]})
        self.assertEqual([each["source_event_id"] for each in events],
                         ["aws-apply:99999-1", "aws-apply:99999-1:pr:99990", "aws-apply:99999-1:pr:99991"])
        self.assertEqual({each["action"] for each in events}, {"deploy.succeeded"})
        failed = audit.github_events("k", {**{"kind": "deploy", "run_id": 1, "run_attempt": 2, "head_sha": "9" * 40,
                                               "finished_at": "2026-12-08T00:00:00Z", "url": "u", "actor": None},
                                            "conclusion": "failure"})
        self.assertEqual([(each["action"], each["result"]) for each in failed], [("deploy.failed", "failed")])

    def test_every_action_an_asset_writes_is_listed(self):
        listed = {entry["action"] for entry in json.loads(audit.EVENTS_CONTRACT.read_text(encoding="utf-8"))["actions"]}
        self.assertLessEqual({"aws.change", "github.pull_request_merged", "deploy.succeeded", "deploy.failed",
                              "deploy.refused"}, listed)


class Bucket:
    """The copy's place as S3 answers for it: what is put, in versions."""

    def __init__(self):
        self.versions, self.markers, self.puts = [], [], []

    def get_paginator(self, name):
        assert name == "list_object_versions"
        return self

    def paginate(self, Bucket, Prefix):  # noqa: N803
        yield {"Versions": self.versions, "DeleteMarkers": self.markers}

    def put_object(self, **put):
        self.puts.append(put)
        self.versions.append({"Key": put["Key"], "ETag": f'"{hashlib.md5(put["Body"]).hexdigest()}"'})


class TheRecordsCopy(unittest.TestCase):
    NOW = datetime.datetime(2027, 1, 4, 5, tzinfo=datetime.timezone.utc)

    def setUp(self):
        self.bucket, self.record = Bucket(), {number: f"digest {number}\nrows\n" for number in (1, 2, 3)}

    def ask(self, sql, *values):
        if "max(digest_no)" in sql:
            return [(max(self.record, default=0),)]
        if "md5(" in sql:
            return [(number, hashlib.md5(text.encode()).hexdigest()) for number, text in self.record.items()]
        return [(self.record[values[0]],)] if values else [(number,) for number in sorted(self.record)]

    def run_hour(self, whole=False):
        found = audit.copied(self.bucket, CONTRACT["audit"])
        audit.ahead(found, self.ask)
        return audit.copy(self.bucket, CONTRACT["audit"], found, self.ask, self.NOW, whole)

    def test_each_digest_goes_there_once_with_its_rows_locked_for_the_contracts_days(self):
        self.assertEqual((self.run_hour(), self.run_hour(whole=True)), (3, 0))
        prefix = CONTRACT["audit"]["copy"]["prefix"]
        self.assertEqual([put["Key"] for put in self.bucket.puts], [f"{prefix}{number}.jsonl" for number in (1, 2, 3)])
        put = self.bucket.puts[0]
        self.assertEqual((put["Body"], put["IfNoneMatch"], put["ObjectLockMode"]), (b"digest 1\nrows\n", "*", "COMPLIANCE"))
        self.assertEqual((put["ObjectLockRetainUntilDate"] - self.NOW).days, CONTRACT["audit"]["copy"]["locked_days"])
        self.record[4] = "digest 4\n"
        self.assertEqual(self.run_hour(), 1)

    def test_a_record_rewritten_or_older_than_its_copy_or_a_covered_copy_is_refused(self):
        self.run_hour()
        self.record[2] = "digest 2\nother rows\n"
        with self.assertRaisesRegex(RuntimeError, r"digest\(s\) \[2\]"):
            self.run_hour(whole=True)
        del self.record[2], self.record[3]
        with self.assertRaisesRegex(RuntimeError, "ends at digest 1 and its copy at 3"):
            self.run_hour()
        self.bucket.markers.append({"Key": self.bucket.puts[1]["Key"]})
        with self.assertRaisesRegex(RuntimeError, r"\[2\] was covered"):
            self.run_hour()


class TheWindowAndTheWitness(unittest.TestCase):
    def test_the_first_run_reads_the_history_and_the_next_from_its_end_less_the_overlap(self):
        now = datetime.datetime(2026, 12, 8, tzinfo=datetime.timezone.utc)
        cloudtrail = CONTRACT["audit"]["cloudtrail"]
        lag = datetime.timedelta(minutes=cloudtrail["overlap_minutes"])
        self.assertEqual(audit.window(None, now, cloudtrail),
                         (now - datetime.timedelta(days=cloudtrail["first_days"]), now - lag))
        since, until = audit.window("2026-12-07T00:00:00+00:00", now, cloudtrail)
        self.assertEqual(since, datetime.datetime(2026, 12, 6, 23, 45, tzinfo=datetime.timezone.utc))
        self.assertEqual(until, now - lag)

    def test_a_digest_the_witness_could_not_sign_stays_pending_and_the_rest_wait_for_it(self):
        calls = []

        def cosign(argv, **_):
            calls.append(argv)
            failed = argv[1] == "sign-blob" and argv[-1].endswith("2.txt")
            if not failed and argv[1] == "sign-blob":
                pathlib.Path(argv[argv.index("--bundle") + 1]).write_text("{}", encoding="utf-8")
            return type("Done", (), {"returncode": 1 if failed else 0})()

        with tempfile.TemporaryDirectory() as scratch:
            pending = pathlib.Path(scratch) / "pending"
            pending.mkdir()
            for number in (3, 1, 2):
                (pending / f"{number}.txt").write_text("synthetic", encoding="utf-8")
            outcome = audit.witness(pathlib.Path(scratch), CONTRACT, lambda line: None, cosign="cosign", run=cosign)
            self.assertEqual(outcome, {"verified": 0, "witnessed": 1, "pending": 3})
            self.assertEqual(sorted(path.name for path in pending.glob("*.bundle.json")), ["1.bundle.json"])
        self.assertEqual([argv[-1].rsplit("/", 1)[-1].rsplit("\\", 1)[-1] for argv in calls], ["1.txt", "2.txt"])
        self.assertEqual(calls[0][calls[0].index("--key") + 1], "awskms:///" + CONTRACT["audit"]["witness_key_alias"])

    def test_the_weekly_check_fails_when_no_declared_key_verifies_a_bundle(self):
        with tempfile.TemporaryDirectory() as scratch:
            verify = pathlib.Path(scratch) / "verify"
            verify.mkdir()
            (verify / "1.txt").write_text("synthetic", encoding="utf-8")
            refuse = lambda argv, **_: type("Done", (), {"returncode": 1})()  # noqa: E731
            with self.assertRaises(RuntimeError):
                audit.witness(pathlib.Path(scratch), CONTRACT, lambda line: None, cosign="cosign", run=refuse)

    def test_the_days_staff_access_is_reviewed_and_what_is_wrong_is_said_without_names(self):
        there = {"address": "192.0.2.7", "through": "198.51.100.9"}
        rows = [("staff:one", "staff.sign_in", "one", there), ("staff:one", "staff.sign_out_idle", "one", there),
                ("staff:one", "staff.member_lookup", "lookup", {**there, "member_ids": ["a", "b"]}),
                ("staff:one", "staff.member_read", "a", {**there, "seen": "businesses"}),
                ("one", "listing.review_read", "review", {**there, "seen": ["x", "y"]}),
                ("one", "listing.staff_list", "/v1/staff/reports",
                 {**there, "seen": {"listing_id": ["x"], "report_id": ["y", "z"]}, "member_ids": []}),
                ("one", "staff.read", "z", {**there, "seen": {}, "member_ids": ["b"]}),
                ("one", "staff.read", "z", {**there, "seen": {}, "member_ids": []})]
        counts = {"staff": 1, "sign_ins": 1, "events": 8, "most_seen_by_one": 5}
        self.assertEqual(audit.reviewed(rows, 5), ([], counts))
        self.assertEqual(audit.reviewed([], 4), ([], {"staff": 0, "sign_ins": 0, "events": 0, "most_seen_by_one": 0}))
        findings, _ = audit.reviewed([*rows, ("staff:two", "staff.member_read", "c", {"address": None})], 4)
        self.assertEqual(len(findings), 3)
        self.assertNotRegex(" ".join(findings), r"192|198|one\b.*two|staff:")

    def test_the_run_reads_the_writers_secret_under_its_own_role(self):
        tags = audit.run_tags(CONTRACT, "digest")
        self.assertTrue(json.loads(tags["ecs/task_overrides"])["taskRoleArn"].endswith(
            f"{CONTRACT['ecs']['run_role_path']}{CONTRACT['tags']['project']}-{CONTRACT['audit']['digest']['role']}"))

    def test_the_code_location_image_carries_the_pinned_cosign_where_the_digest_runs_it(self):
        root = PLATFORM.parents[1]
        dockerfile = (PLATFORM / "orchestration" / "deploy" / "Dockerfile.aws").read_text(encoding="utf-8")
        self.assertIn(f"COPY --from=foundation-cosign:local --chmod=0755 /cosign {audit.COSIGN}", dockerfile)
        bake = json.loads((root / "docker-bake.json").read_text(encoding="utf-8"))
        self.assertEqual(bake["target"]["code-location"]["contexts"]["foundation-cosign:local"], ".build/cosign")

    def test_the_two_assets_are_defined_only_while_the_contract_turns_them_on(self):
        try:
            import dagster  # noqa: F401
        except ImportError:
            self.skipTest("Dagster is installed in CI")

        def keys(enabled):
            platform = json.loads(json.dumps(CONTRACT))
            platform["audit"]["enabled"] = enabled
            graph = audit.definitions(platform).resolve_asset_graph()
            return {key.to_user_string() for key in graph.get_all_asset_keys()}

        self.assertEqual(keys(False), set())
        self.assertEqual(keys(True), {"audit/import", "audit/digest"})

    def test_the_host_s_retired_witness_key_still_verifies_the_host_s_bundles(self):
        # The host's 260 digests were witnessed with its cosign key (W130c, 2026-12-11): the weekly check holds it.
        declared = audit.declared_keys(CONTRACT)
        self.assertEqual(declared[0], f"awskms:///{CONTRACT['audit']['witness_key_alias']}")
        host = audit.RETIRED_KEYS / "host.pub"
        self.assertIn(str(host), declared)
        text = host.read_text(encoding="ascii")
        self.assertTrue(text.startswith("-----BEGIN PUBLIC KEY-----\n") and text.endswith("-----END PUBLIC KEY-----\n"))


if __name__ == "__main__":
    unittest.main()
