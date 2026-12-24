"""The erasure run erases every leaving again each day and only the run marks one done (foundation_dagster/privacy.py).

What failing this prevents: a leaving that a restored database brings back and nobody erases again; a leaving the member
service could mark done itself; a member erased before the days the owner set are over, or shown again because a restore
took their leaving back in them; a run that calls itself finished while erase answered for fewer members than it was
given; a leaving past its days and the 10-day deadline that no alarm names.
"""

import datetime
import io
import json
import pathlib
import sys
import unittest
import urllib.error
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

import aws_stack  # noqa: E402
from fake_aws import fake_boto3  # noqa: E402
from foundation_dagster import privacy  # noqa: E402

try:
    import dagster
except ImportError:  # the code location's own tests run with it; the rest run anywhere
    dagster = None

NOW = datetime.datetime(2027, 1, 20, tzinfo=datetime.timezone.utc)
LEDGER = privacy.retention()["ledger"]


def days_ago(days):
    return NOW - datetime.timedelta(days=days)


class FakeS3:
    def __init__(self, objects):
        self.objects, self.put = objects, []

    def get_paginator(self, _name):
        return self

    def paginate(self, Bucket, Prefix):
        yield {"Contents": [{"Key": key, "LastModified": at} for key, at in self.objects.items() if key.startswith(Prefix)]}

    def put_object(self, Bucket, Key, Body, ContentType):
        self.put.append((Key, json.loads(Body)))


def line(member, sub, **deleted):
    return {"member_id": member, "zitadel_sub": sub, "deleted": {"contact_version": 0, **deleted}}


class TheLedger(unittest.TestCase):
    def test_requests_and_results_come_from_their_own_prefixes(self):
        s3 = FakeS3({f"{LEDGER['requests_prefix']}m1.json": days_ago(2), f"{LEDGER['requests_prefix']}m2.json": days_ago(1),
                     f"{LEDGER['results_prefix']}m1.json": days_ago(1), f"{LEDGER['requests_prefix']}nested/x.json": NOW})
        requests, results = privacy.ledger(s3, "bucket", LEDGER)
        self.assertEqual(requests, {"m1": days_ago(2), "m2": days_ago(1)})
        self.assertEqual(results, {"m1"})

    def test_a_request_past_the_deadline_with_no_result_is_overdue(self):
        requests = {"done": days_ago(30), "now": days_ago(30), "late": days_ago(11), "young": days_ago(3)}
        self.assertEqual(privacy.overdue(requests, {"done"}, {"now"}, NOW, 10), ["late"])

    def test_a_member_is_erased_only_once_their_days_since_the_request_are_over(self):
        requests = {"over": days_ago(31), "today": days_ago(30), "young": days_ago(29), "new": NOW}
        self.assertEqual(privacy.split(requests, set(), NOW, 30), (["over", "today"], ["new", "young"]))
        self.assertEqual(privacy.split(requests, {"young"}, NOW, 30), (["over", "today", "young"], ["new"]),
                         "one erased before their days is erased again after a restore")

    def test_only_an_erasure_that_deletes_takes_an_order_and_it_names_who_gave_it(self):
        platform = {"privacy": {"erase": {"delete": True}}}
        order = {"reason": " they asked ", "ordered_by": "github:99999", "erase_now": ["99999999-0000-7000-8000-000000000001"]}
        self.assertEqual(privacy.run_config("privacy_erasure", {"reason": "count"}, platform), {})
        self.assertEqual(privacy.run_config("privacy_erasure", order, platform),
                         {"ops": {privacy.OP: {"config": {**order, "reason": "they asked"}}}})
        for lane, given, delete in (("event_log_cleanup", order, True), ("privacy_erasure", order, False),
                                    ("privacy_erasure", {**order, "ordered_by": "someone"}, True),
                                    ("privacy_erasure", {**order, "erase_now": []}, True),
                                    ("privacy_erasure", {**order, "erase_now": ["x"]}, True),
                                    ("privacy_erasure", {key: order[key] for key in ("reason", "erase_now")}, True)):
            with self.assertRaises(ValueError):
                privacy.run_config(lane, given, {"privacy": {"erase": {"delete": delete}}})


class TheStores(unittest.TestCase):
    def test_erase_answers_for_every_member_or_the_run_fails(self):
        def run(command, env, **_):
            self.assertEqual(command[1:], ["erase", "--keep", "consent_record=1095", "--keep", "ownership_document=30",
                                           "--keep", "rejoin_check=365", "--at-once", "seal_certificate", "--now", "m1",
                                           "--ordered-by=github:9", "--reason=they asked", "--waiting", "w1", *members])
            self.assertIn("FOUNDATION_PLATFORM_MEMBER_API_DATABASE_URL", env)
            self.assertEqual(env["FOUNDATION_PLATFORM_MEMBER_API_CONTACT_KEYS"], "s3://keys/members/")
            self.assertEqual(env["FOUNDATION_PLATFORM_MEMBER_API_PAPERS"], "s3://papers/papers/")
            out = "\n".join(json.dumps(each) for each in [
                {"member_id": "w1", "waiting": True, "left_at_restored": True}, line("m1", "1"),
                {"member_id": "m2", "skipped": "unknown"}])
            return type("Done", (), {"returncode": 0, "stdout": out, "stderr": ""})

        days, papers = privacy.kept(privacy.retention(), "member"), privacy.at_once(privacy.retention())
        order = {"erase_now": ["m1"], "ordered_by": "github:9", "reason": "they asked"}
        members = ["m1", "m2"]
        found = privacy.erase_members(members, ["w1"], "postgres://x", days, "s3://keys/members/",
                                      "s3://papers/papers/", papers, order, run=run)
        self.assertEqual(found["m2"]["skipped"], "unknown")
        self.assertTrue(found["w1"]["left_at_restored"])
        with self.assertRaises(RuntimeError):
            members = ["m1", "m2", "m3"]
            privacy.erase_members(members, ["w1"], "postgres://x", days, "s3://keys/members/",
                                  "s3://papers/papers/", papers, order, run=run)

    def test_erase_owner_closes_the_erased_members_listings_or_the_run_fails(self):
        days = privacy.kept(privacy.retention(), "listing")
        self.assertEqual(days, {"dispute_record": 1095, "listing_advertisement": 183})

        def run(command, env, **_):
            self.assertEqual(command[:6], [privacy.LISTING_API, "erase-owner", "--keep", "dispute_record=1095",
                                           "--keep", "listing_advertisement=183"])
            self.assertIn("FOUNDATION_PLATFORM_LISTING_ERASE_DATABASE_URL", env)
            out = json.dumps({"owners": len(command) - 6, "listings_closed": 3, "already_closed": 1, "listings_expired": 2})
            return type("Done", (), {"returncode": 0, "stdout": out + "\n", "stderr": ""})

        self.assertEqual(privacy.erase_owners(["m1", "m2"], "postgres://x", days, run=run)["listings_closed"], 3)
        self.assertEqual(privacy.erase_owners([], "postgres://x", days, run=run)["listings_expired"], 2,
                         "the listings past their period end on a day with no leaving too")
        with self.assertRaises(RuntimeError):
            privacy.erase_owners(["m1", "m2"], "postgres://x", days,
                                 run=lambda *_, **__: type("Done", (), {"returncode": 1, "stdout": "", "stderr": "no"}))

    def test_the_photos_are_named_first_and_the_store_is_not_changed(self):
        def run(command, **_):
            self.assertEqual(command[2:], ["--photos", "--keep", "listing_advertisement=183"])
            return type("Done", (), {"returncode": 0, "stdout": '["media/listing-photo/sha256/a.jpg"]\n', "stderr": ""})

        self.assertEqual(privacy.listing_photos("postgres://x", {"listing_advertisement": 183}, run=run),
                         ["media/listing-photo/sha256/a.jpg"])

    def test_photos_are_deleted_in_batches_and_a_refusal_fails_the_run(self):
        class Store:
            def __init__(self, errors=()):
                self.calls, self.errors = [], list(errors)

            def delete_objects(self, Bucket, Delete):
                self.calls.append((Bucket, [each["Key"] for each in Delete["Objects"]]))
                return {"Errors": self.errors}

        store = Store()
        keys = [f"k{n}" for n in range(privacy.DELETE_BATCH + 1)]
        privacy.delete_objects(store, "b", keys)
        self.assertEqual([len(batch) for _, batch in store.calls], [privacy.DELETE_BATCH, 1])
        with self.assertRaises(RuntimeError):
            privacy.delete_objects(Store([{"Key": "k0", "Code": "AccessDenied"}]), "b", ["k0"])

    def test_a_marker_stays_only_beside_a_photo_a_shown_version_names(self):
        def run(command, **_):
            self.assertEqual(command[2:], ["--shown-photos"])
            return type("Done", (), {"returncode": 0, "stdout": '["media/listing-photo/sha256/a.jpg"]\n', "stderr": ""})

        shown = lambda: privacy.shown_photos("postgres://x", run=run)  # noqa: E731

        class Store:
            def get_paginator(self, name):
                assert name == "list_objects_v2"
                return self

            def paginate(self, Bucket, Prefix):
                assert (Bucket, Prefix) == ("b", privacy.marker_prefix())
                return [{"Contents": [{"Key": f"{Prefix}a.jpg"}, {"Key": f"{Prefix}b.png"}]}, {}]

        self.assertEqual(privacy.marker_prefix(), "media/listing-photo/public/")
        self.assertEqual(privacy.stale_markers(Store(), "b", privacy.marker_prefix(), "media/listing-photo/sha256/", shown),
                         ["media/listing-photo/public/b.png"])

    def test_each_hidden_photo_is_queued_once_for_its_purge_and_a_refusal_fails_the_run(self):
        class Queue:
            def __init__(self, failed=()):
                self.calls, self.failed = [], list(failed)

            def send_message_batch(self, QueueUrl, Entries):
                self.calls.append((QueueUrl, [each["MessageBody"] for each in Entries]))
                return {"Failed": self.failed}

        platform = aws_stack.contract()
        queue = Queue()
        keys = [f"media/listing-photo/sha256/{n:064x}.jpg" for n in range(privacy.SEND_BATCH + 1)]
        privacy.purge(queue, platform, keys + keys[:3])
        self.assertEqual([len(bodies) for _, bodies in queue.calls], [privacy.SEND_BATCH, 1])
        self.assertEqual(sorted(body for _, bodies in queue.calls for body in bodies), sorted(keys))
        self.assertTrue(queue.calls[0][0].endswith(f"/{platform['account']['id']}/"
                                                   f"{platform['listing_api']['photo_purge']['queue']}"))
        with self.assertRaises(RuntimeError):
            privacy.purge(Queue([{"Id": "0", "Code": "AccessDenied"}]), platform, keys[:1])

    def test_the_photo_prefix_is_the_copy_lanes(self):
        platform = aws_stack.contract()
        self.assertEqual(privacy.photo_prefixes(platform), ["media/listing-photo/sha256/"])

    def test_zitadel_is_asked_again_only_after_a_first_erase_or_a_restore(self):
        results = {"old", "restored"}
        self.assertTrue(privacy.changed(line("new", "1"), results))
        self.assertTrue(privacy.changed(line("restored", "2", contact_version=1), results))
        self.assertFalse(privacy.changed(line("old", "3"), results))
        self.assertFalse(privacy.changed({"member_id": "never", "skipped": "unknown"}, results))

    def test_a_result_is_written_when_the_run_changed_something(self):
        s3 = FakeS3({})
        lines = {"new": line("new", "1"), "old": line("old", "2"), "back": line("back", "3", contact_version=2)}
        self.assertEqual(privacy.record(s3, "bucket", LEDGER, lines, {"old", "back"}, NOW), ["back", "new"])
        self.assertTrue(all(key.startswith(LEDGER["results_prefix"]) for key, _body in s3.put))
        self.assertEqual(s3.put[0][1]["deleted"]["contact_version"], 2)

    def test_delete_user_deletes_members_counts_missing_ones_and_refuses_staff_and_machines(self):
        asked = []
        users = {"1": {"human": {}}, "4": {"machine": {}}, "5": {"human": {}}, "6": {"human": {}}, "7": {"human": {}},
                 "3": {"human": {}}}

        def urlopen(request, timeout):
            path = request.full_url.removeprefix("http://localhost:8080")
            asked.append((request.get_method(), path, request.headers["Host"]))
            subject = path.rsplit("/", 1)[-1]
            if request.get_method() == "POST":
                body = json.loads(request.data)
                if path.endswith("/memberships/_search"):
                    subject = path.split("/")[-3]
                    return io.BytesIO(json.dumps({"result": [{"iam": {}}] if subject in {"6", "7"} else []}).encode())
                subject = body["queries"][0]["userIdQuery"]["userId"]
                return io.BytesIO(json.dumps({"result": [{}] if subject == "5" else []}).encode())
            if subject == "2":
                raise urllib.error.HTTPError(request.full_url, 404, "gone", {}, io.BytesIO())
            if subject == "3" and request.get_method() == "DELETE":
                raise urllib.error.HTTPError(request.full_url, 500, "no", {}, io.BytesIO())
            return io.BytesIO(json.dumps({"user": users[subject]} if request.get_method() == "GET" else {}).encode())

        self.assertEqual(privacy.delete_subjects("http://localhost:8080", "id.example", "t", ["1", "2"], urlopen), (1, 1))
        self.assertEqual(asked[3], ("DELETE", "/v2/users/1", "id.example"))
        for refused in (["4"], ["5"], ["6"], ["7"], ["3"], ["../users"]):
            asked.clear()
            with self.assertRaises(RuntimeError):
                privacy.delete_subjects("http://localhost:8080", "id.example", "t", refused, urlopen)
            if refused != ["3"]:
                self.assertNotIn("DELETE", [method for method, _path, _host in asked])

    def test_each_batch_is_one_execution_and_a_failed_one_fails_the_run(self):
        platform = aws_stack.contract()
        erase = platform["privacy"]["erase"]

        class FakeSfn:
            def __init__(self, ending):
                self.ending, self.started, self.polls = ending, [], 0

            def start_execution(self, stateMachineArn, input):
                self.started.append((stateMachineArn, json.loads(input)["subjects"]))
                return {"executionArn": f"e{len(self.started)}"}

            def describe_execution(self, executionArn):
                self.polls += 1
                return {"status": "RUNNING" if self.polls % 2 else self.ending}

        subjects = [str(each) for each in range(erase["subjects_per_task"] + 1)]
        sfn = FakeSfn("SUCCEEDED")
        privacy.delete_users(sfn, platform, subjects, sleep=lambda _seconds: None)
        self.assertEqual([len(batch.split(",")) for _arn, batch in sfn.started], [erase["subjects_per_task"], 1])
        self.assertTrue(sfn.started[0][0].endswith(f":stateMachine:{erase['launcher']}"))
        with self.assertRaises(RuntimeError):
            privacy.delete_users(FakeSfn("FAILED"), platform, ["1"], sleep=lambda _seconds: None)


class OnlyTheRunMarksALeavingDone(unittest.TestCase):
    def test_the_run_starts_no_task_itself_only_the_fixed_launcher(self):
        policy = aws_stack.statements("data.aws_iam_policy_document.privacy_erase")
        actions = {action for each in policy.values() for action in each["actions"]}
        self.assertFalse({"ecs:RunTask", "iam:PassRole"} & actions)
        self.assertEqual(policy["StartTheZitadelErase"]["resources"], ["${local.privacy_launcher}"])

    def test_only_the_run_deletes_copied_photos_and_only_under_the_photo_prefix(self):
        policy = aws_stack.statements("data.aws_iam_policy_document.privacy_erase")
        self.assertEqual(policy["ForgetTheCopiedPhotos"]["actions"], ["s3:DeleteObject"])
        self.assertEqual(policy["AskTheVendorForThePhotos"]["resources"], ["${aws_lambda_alias.privacy_erase.arn}"])
        copy_lane = aws_stack.statements("data.aws_iam_policy_document.lane")
        actions = {action for each in copy_lane.values() for action in each.get("actions", [])}
        self.assertFalse({"s3:DeleteObject", "s3:DeleteObjectVersion"} & actions, "the copy is kept by a side that cannot delete")

    def test_the_run_reads_the_two_erasure_roles_and_no_other_secret(self):
        policy = aws_stack.statements("data.aws_iam_policy_document.privacy_erase")
        reads = [each["resources"] for each in policy.values() if "secretsmanager:GetSecretValue" in each["actions"]]
        self.assertEqual(reads, [["${aws_secretsmanager_secret.foundation_erasure.arn}"]])

    def test_each_erasure_role_connects_with_its_own_keys_of_the_one_secret(self):
        platform = aws_stack.contract()
        secret = {"host": "db.example.invalid", "port": 5432, "dbname": "foundation",
                  "member_erase_username": "eraser_a", "member_erase_password": "p@a",
                  "listing_eraser_username": "eraser_b", "listing_eraser_password": "p/b"}

        class Client:
            def get_secret_value(self, SecretId):
                assert SecretId == platform["database"]["foundation"]["erasure_secret"]
                return {"SecretString": json.dumps(secret)}

        self.assertTrue(privacy.database_url(Client(), platform).startswith("postgres://eraser_a:p%40a@db.example.invalid:5432/foundation?"))
        self.assertTrue(privacy.database_url(Client(), platform, "listing_eraser").startswith("postgres://eraser_b:p%2Fb@"))

    def test_the_launcher_overrides_the_subjects_alone(self):
        machine = aws_stack.body("aws_sfn_state_machine.privacy_erase")
        text = json.dumps(machine["definition"])
        self.assertNotIn("Command", text)
        self.assertIn("^[0-9]+(,[0-9]+)*$", text)

    def test_the_member_task_only_creates_requests(self):
        [put] = [each for each in aws_stack.statements("data.aws_iam_policy_document.member_api").values()]
        self.assertEqual(put["actions"], ["s3:PutObject"])
        self.assertEqual(put["resources"], ["${aws_s3_bucket.audit.arn}/${local.erasure_ledger.requests_prefix}*"])
        [create_only] = put["condition"]
        self.assertEqual((create_only["variable"], create_only["values"]), ("s3:if-none-match", ["*"]))

    def test_the_run_writes_results_and_never_a_request(self):
        policy = aws_stack.statements("data.aws_iam_policy_document.privacy_erase")
        writes = [each for each in policy.values() if "s3:PutObject" in each["actions"]]
        self.assertEqual([each["resources"] for each in writes],
                         [["${aws_s3_bucket.audit.arn}/${local.erasure_ledger.results_prefix}*"]])
        self.assertNotEqual(LEDGER["requests_prefix"], LEDGER["results_prefix"])
        self.assertFalse(LEDGER["requests_prefix"].startswith(LEDGER["results_prefix"]))
        self.assertFalse(LEDGER["results_prefix"].startswith(LEDGER["requests_prefix"]))


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class DefinedWithTheMemberService(unittest.TestCase):
    def test_nothing_is_defined_while_the_member_service_does_not_run(self):
        platform = privacy.collect_lane.contract()  # its schedules placed, as the location reads it
        platform["member_api"]["service"]["desired_count"] = 0
        self.assertEqual(len(list(privacy.definitions(platform).assets or [])), 0)

    def test_the_asset_and_its_sensor_once_it_runs(self):
        platform = privacy.collect_lane.contract()  # its schedules placed, as the location reads it
        platform["member_api"]["service"]["desired_count"] = 1
        defs = privacy.definitions(platform)
        self.assertEqual([asset.key.path for asset in defs.assets], [["privacy", "erasure"]])
        [sensor], [job] = defs.sensors, defs.jobs
        self.assertEqual((job.name, job.run_tags), ("privacy_erasure_job", sensor.run_tags))
        self.assertIn("privacy-erase", json.loads(sensor.run_tags["ecs/task_overrides"])["taskRoleArn"])

    def test_a_run_changes_nothing_while_the_contract_does_not_delete(self):
        platform = privacy.collect_lane.contract()
        platform["member_api"]["service"]["desired_count"] = 1
        platform["privacy"]["erase"]["delete"] = False
        [erasure] = privacy.definitions(platform).assets
        now = datetime.datetime.now(datetime.timezone.utc)
        photo = privacy.photo_prefixes(platform)[0]
        shown, hidden = f"{privacy.marker_prefix()}a.jpg", f"{privacy.marker_prefix()}b.jpg"

        def run(requests):
            s3 = FakeS3({f"{LEDGER['requests_prefix']}{member}.json": at for member, at in requests.items()}
                        | {f"{LEDGER['results_prefix']}done.json": now, shown: now, hidden: now})
            session = mock.Mock()
            session.client.side_effect = lambda name: {"s3": s3}.get(name, mock.Mock(spec=[]))
            answers = {"--photos": [f"{photo}c.jpg", "elsewhere/d.jpg"], "--shown-photos": [f"{photo}a.jpg"]}
            # Any other call of a store, a queue or a machine fails the run: the mocks above have no method.
            with fake_boto3(), mock.patch.object(privacy, "database_url", return_value="postgres://x"), \
                    mock.patch.object(privacy, "erase_owner", side_effect=lambda ask, *_: answers[ask[0]]), \
                    mock.patch.object(privacy.collect_lane, "vended", return_value={"bucket": "b"}), \
                    mock.patch.object(privacy.collect_lane, "object_store", return_value=s3):
                sys.modules["boto3"].Session.return_value = session
                result = erasure(dagster.build_asset_context())
            self.assertEqual(s3.put, [])
            return result.metadata

        terms = privacy.retention()
        ago = lambda days: now - datetime.timedelta(days=days)  # noqa: E731
        over = terms["after_leave_days"]
        self.assertEqual(run({"done": ago(over), "new": ago(over), "young": ago(over - 1)}),
                         {"requests": 3, "members_waiting": 1, "members_to_erase": 1, "photos_to_delete": 1,
                          "markers_to_delete": 1})
        with self.assertRaisesRegex(RuntimeError, "deadline"):
            run({"late": ago(over + terms["request_deadline_days"] + 1)})

    def test_a_run_erases_the_members_whose_days_are_over_and_only_holds_the_others_as_left(self):
        platform = privacy.collect_lane.contract()
        platform["member_api"]["service"]["desired_count"] = 1
        platform["privacy"]["erase"]["delete"] = True
        [erasure] = privacy.definitions(platform).assets
        now = datetime.datetime.now(datetime.timezone.utc)
        over = privacy.retention()["after_leave_days"]
        s3 = FakeS3({f"{LEDGER['requests_prefix']}{member}.json": now - datetime.timedelta(days=days)
                     for member, days in (("old", over), ("asked", 1), ("young", over - 1))})
        order = {"erase_now": ["asked"], "ordered_by": "github:9", "reason": "they asked"}
        session = mock.Mock()
        session.client.side_effect = lambda name: {"s3": s3}.get(name, mock.Mock(spec=[]))
        asked = {}

        def erase_members(members, waiting, _url, _days, _keys, _papers_at, papers, given):
            asked["erase"] = (members, waiting, papers, given)
            return {"old": line("old", "1", contact_version=1), "asked": line("asked", "2", contact_version=1),
                    "young": {"member_id": "young", "waiting": True, "left_at_restored": True, "papers": 1}}

        def erase_owners(members, *_):
            asked["listings"] = members
            return {"listings_closed": 2, "listings_expired": 0, "reports_expired": 0}

        def delete_users(_client, _platform, subjects):
            asked["zitadel"] = subjects

        with fake_boto3(), mock.patch.multiple(
                privacy, database_url=lambda *_: "postgres://x", listing_photos=lambda *_: [],
                erase_members=erase_members, erase_owners=erase_owners, delete_users=delete_users,
                delete_stale_markers=lambda *_, **__: 0):
            sys.modules["boto3"].Session.return_value = session
            with self.assertRaisesRegex(RuntimeError, "never asked to leave"):
                erasure(dagster.build_asset_context(asset_config={**order, "erase_now": ["stranger"]}))
            self.assertEqual(asked, {})
            result = erasure(dagster.build_asset_context(asset_config=order))
        self.assertEqual(asked, {"erase": (["asked", "old"], ["young"], ["seal_certificate"], order),
                                 "listings": ["asked", "old", "young"], "zitadel": ["1", "2"]},
                         "a waiting member's listings come down and nothing but the papers of at_once is deleted")
        self.assertEqual([key for key, _body in s3.put],
                         [f"{LEDGER['results_prefix']}{member}.json" for member in ("asked", "old")])
        self.assertEqual((result.metadata["erased"], result.metadata["members_waiting"], result.metadata["skipped"],
                          result.metadata["papers_at_once"]), (2, 1, 0, 1))


if __name__ == "__main__":
    unittest.main()
