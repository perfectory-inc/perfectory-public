"""The erasure run makes the stores follow the erasure ledger each day (foundation_dagster/privacy.py).

What failing this prevents: a leaving that a restored database brings back and nobody erases again; a leaving the member
service could mark done itself; a member who came back taken for one who left, their listings closed or their sign-in
deleted; a run that calls itself finished while erase answered for fewer members than it was given, or while a member's
ledger did not answer, or while the ledger holds no result of a member it erased.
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


class FakeS3:
    def __init__(self, objects):
        self.objects, self.put = [*objects], []

    def get_paginator(self, _name):
        return self

    def paginate(self, Bucket, Prefix, Delimiter=None):
        under = [key for key in self.objects if key.startswith(Prefix)]
        deeper = {key for key in under if Delimiter and Delimiter in key[len(Prefix):]}
        yield {"Contents": [{"Key": key} for key in under if key not in deeper],
               "CommonPrefixes": [{"Prefix": each} for each in
                                  sorted({Prefix + key[len(Prefix):].split("/")[0] + "/" for key in deeper})]}

    def put_object(self, Bucket, Key, Body, ContentType):
        self.put.append((Key, json.loads(Body)))
        self.objects.append(Key)


def line(member, sub, **deleted):
    return {"member_id": member, "zitadel_sub": sub, "deleted": {"contact_version": 0, **deleted}}


class TheLedger(unittest.TestCase):
    def test_the_members_and_the_results_come_from_their_own_prefixes(self):
        requests, results = LEDGER["requests_prefix"], LEDGER["results_prefix"]
        records = [f"{requests}m1/1.json", f"{requests}m1/2.json", f"{requests}m2/1.json", f"{results}m1.json"]
        self.assertEqual(privacy.ledger(FakeS3(records), "bucket", LEDGER), ({"m1", "m2"}, {"m1"}))
        with self.assertRaisesRegex(RuntimeError, "under no member"):
            privacy.ledger(FakeS3([*records, f"{requests}m3.json"]), "bucket", LEDGER)

    def test_only_the_erasure_takes_an_order_and_it_names_who_gave_it(self):
        order = {"reason": " they asked ", "ordered_by": "github:99999", "erase_now": ["99999999-0000-7000-8000-000000000001"]}
        self.assertEqual(privacy.run_config("privacy_erasure", {"reason": "after a restore"}), {})
        self.assertEqual(privacy.run_config("privacy_erasure", order),
                         {"ops": {privacy.OP: {"config": {**order, "reason": "they asked"}}}})
        for lane, given in (("event_log_cleanup", order), ("privacy_erasure", {**order, "ordered_by": "someone"}),
                            ("privacy_erasure", {**order, "erase_now": []}),
                            ("privacy_erasure", {**order, "erase_now": ["x"]}),
                            ("privacy_erasure", {key: order[key] for key in ("reason", "erase_now")})):
            with self.assertRaises(ValueError):
                privacy.run_config(lane, given)


class TheStores(unittest.TestCase):
    def test_erase_answers_for_every_member_or_the_run_fails(self):
        platform, terms = aws_stack.contract(), privacy.retention()

        def run(command, env, **_):
            self.assertEqual(command[1:], ["erase", "--keep", "access_record=730", "--keep", "consent_record=1095", "--keep", "dispute_record=1095",
                                           "--keep", "ownership_document=30", "--keep", "rejoin_check=365", "--after-leave-days", "30", "--at-once",
                                           "seal_certificate", "--now", "m1", "--ordered-by=github:9",
                                           "--reason=they asked", *members])
            self.assertIn("FOUNDATION_PLATFORM_MEMBER_API_DATABASE_URL", env)
            self.assertEqual([env[f"FOUNDATION_PLATFORM_MEMBER_API_{name}"] for name in
                              ("CONTACT_KEYS", "PAPERS", "ERASURE_LEDGER")],
                             [privacy.contact_keys(platform), privacy.member_papers(platform),
                              f"s3://{platform['audit']['bucket']}/{LEDGER['requests_prefix']}"])
            out = "\n".join(json.dumps(each) for each in [line("m1", "1"), {"member_id": "m2", "skipped": "unknown"}])
            return type("Done", (), {"returncode": 0, "stdout": out, "stderr": ""})

        order = {"erase_now": ["m1"], "ordered_by": "github:9", "reason": "they asked"}
        members = ["m1", "m2"]
        found = privacy.erase_members(members, "postgres://x", platform, terms, order, run=run)
        self.assertEqual(found["m2"]["skipped"], "unknown")
        with self.assertRaises(RuntimeError):
            members = ["m1", "m2", "m3"]
            privacy.erase_members(members, "postgres://x", platform, terms, order, run=run)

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

    def test_the_photos_that_left_are_asked_for_and_told_once_deleted(self):
        keys = ["media/listing-photo/sha256/a.jpg"]

        def run(command, input, **_):
            [asked] = command[2:]
            answer = {"--photos": keys, "--photos-left": len(json.loads(input or "[]"))}[asked]
            return type("Done", (), {"returncode": 0, "stdout": f"{json.dumps(answer)}\n", "stderr": ""})

        self.assertEqual(privacy.listing_photos("postgres://x", run=run), keys)
        self.assertEqual(privacy.photos_left(keys, "postgres://x", run=run), 1)

    def test_a_store_that_does_not_answer_or_names_no_photo_loses_none(self):
        def said(code, out):
            return lambda *_, **__: type("Done", (), {"returncode": code, "stdout": out, "stderr": "no"})

        for code, out in ((1, ""), (0, "")):
            with self.assertRaises((RuntimeError, ValueError)):
                privacy.listing_photos("postgres://x", run=said(code, out))
        session, none = mock.Mock(), privacy.listing_photos("postgres://x", run=said(0, "[]\n"))
        privacy.delete_photos(session, privacy.collect_lane.contract(), none, "run")
        self.assertEqual(session.mock_calls, [])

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
        for untouched in ("skipped", "waiting", "returned", "unreadable"):
            self.assertFalse(privacy.changed({"member_id": "never", untouched: True}, results), untouched)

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

        self.assertTrue(privacy.collect_lane.database_url(Client(), platform, "member_erase").startswith("postgres://eraser_a:p%40a@db.example.invalid:5432/foundation?"))
        self.assertTrue(privacy.collect_lane.database_url(Client(), platform, "listing_eraser").startswith("postgres://eraser_b:p%2Fb@"))
        with self.assertRaises(KeyError, msg="a role the contract does not name"):
            privacy.collect_lane.database_url(Client(), platform, "eraser")

    def test_the_launcher_overrides_the_subjects_alone(self):
        machine = aws_stack.body("aws_sfn_state_machine.privacy_erase")
        text = json.dumps(machine["definition"])
        self.assertNotIn("Command", text)
        self.assertIn("^[0-9]+(,[0-9]+)*$", text)

    def test_a_record_is_read_and_created_and_never_rewritten(self):
        policy = aws_stack.statements("data.aws_iam_policy_document.erasure_ledger")
        records = "${aws_s3_bucket.audit.arn}/${local.erasure_ledger.requests_prefix}*"
        self.assertEqual({sid: (each["actions"], each["resources"]) for sid, each in policy.items()}, {
            "ListAMembersRecords": (["s3:ListBucket"], ["${aws_s3_bucket.audit.arn}"]),
            "ReadARecord": (["s3:GetObject"], [records]), "CreateARecord": (["s3:PutObject"], [records])})
        [create_only] = policy["CreateARecord"]["condition"]
        self.assertEqual((create_only["variable"], create_only["values"]), ("s3:if-none-match", ["*"]))

    def test_only_the_run_writes_results(self):
        results = "${aws_s3_bucket.audit.arn}/${local.erasure_ledger.results_prefix}*"
        policy = aws_stack.statements("data.aws_iam_policy_document.privacy_erase")
        self.assertEqual([each["resources"] for each in policy.values() if "s3:PutObject" in each["actions"]], [[results]])
        self.assertNotIn(results, json.dumps(aws_stack.body("data.aws_iam_policy_document.member_import")))
        self.assertFalse(LEDGER["requests_prefix"].startswith(LEDGER["results_prefix"]))
        self.assertFalse(LEDGER["results_prefix"].startswith(LEDGER["requests_prefix"]))


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class DefinedWithTheMemberService(unittest.TestCase):
    def test_nothing_is_defined_while_the_member_service_does_not_run(self):
        platform = privacy.collect_lane.contract()  # its schedules placed, as the location reads it
        platform["member_api"]["service"]["scaling"]["min_tasks"] = 0
        self.assertEqual(len(list(privacy.definitions(platform).assets or [])), 0)

    def test_the_asset_and_its_sensor_once_it_runs(self):
        platform = privacy.collect_lane.contract()  # its schedules placed, as the location reads it
        platform["member_api"]["service"]["scaling"]["min_tasks"] = 1
        defs = privacy.definitions(platform)
        self.assertEqual([asset.key.path for asset in defs.assets], [["privacy", "erasure"]])
        [sensor], [job] = defs.sensors, defs.jobs
        self.assertEqual((job.name, job.run_tags), ("privacy_erasure_job", sensor.run_tags))
        self.assertIn("privacy-erase", json.loads(sensor.run_tags["ecs/task_overrides"])["taskRoleArn"])

    def test_a_run_erases_holds_and_leaves_alone_as_the_ledger_says(self):
        platform = privacy.collect_lane.contract()
        platform["member_api"]["service"]["scaling"]["min_tasks"] = 1
        [erasure] = privacy.definitions(platform).assets
        answers = {"old": line("old", "1", contact_version=1), "asked": line("asked", "2", contact_version=1),
                   "young": {"member_id": "young", "waiting": True, "restored": True, "papers": 1},
                   "back": {"member_id": "back", "returned": True, "restored": False}}
        order = {"erase_now": ["asked"], "ordered_by": "github:9", "reason": "they asked"}
        [prefix] = privacy.photo_prefixes(platform)
        photos = [f"{prefix}a.jpg", "media/images/an-old-sites.jpg"]

        def run(answers, config, ledger=FakeS3, refused=None, unread=None):
            s3, asked = ledger([f"{LEDGER['requests_prefix']}{member}/1.json" for member in answers]), {}
            session = mock.Mock()
            session.client.side_effect = lambda name: {"s3": s3}.get(name, mock.Mock(spec=[]))

            def erase_members(members, _url, _platform, _terms, given):
                asked["erase"] = (members, given)
                return answers

            def erase_owners(members, *_):
                asked["listings"] = members
                return {"listings_closed": 2, "listings_expired": 0, "reports_expired": 0}

            def listing_photos(_url):
                self.assertIn("listings", asked, "the rows leave before the files they named")
                if unread:
                    raise RuntimeError(unread)
                return photos

            def delete_photos(_session, _platform, keys, _run):
                if refused:
                    raise RuntimeError(refused)
                asked["photos"] = keys

            def photos_left(keys, _url):
                self.assertIn("photos", asked, "a photo is forgotten once its file is deleted")
                asked["forgotten"] = keys

            def delete_users(_client, _platform, subjects):
                asked["zitadel"] = subjects

            with fake_boto3(), mock.patch.object(privacy.collect_lane, "database_url", lambda *_: "postgres://x"), mock.patch.multiple(
                    privacy, listing_photos=listing_photos, delete_photos=delete_photos, photos_left=photos_left,
                    erase_members=erase_members, erase_owners=erase_owners, delete_users=delete_users,
                    purge=lambda *_: None, delete_stale_markers=lambda *_: 0), mock.patch.object(dagster.DagsterLogManager, "info") as said:
                sys.modules["boto3"].Session.return_value = session
                try:
                    done = erasure(dagster.build_asset_context(asset_config=config)).metadata
                except RuntimeError as failed:
                    done = str(failed)
            counts[:] = [json.loads(call.args[0].removeprefix("member erasure: ")) for call in said.call_args_list]
            return done, asked, [key for key, _body in s3.put]

        counts = []
        done, asked, _written = run(answers, {**order, "erase_now": ["stranger"]})
        self.assertIn("never asked to leave", done)
        self.assertEqual(asked, {})
        done, asked, written = run(answers, order)
        self.assertEqual(asked, {"erase": (["asked", "back", "old", "young"], order), "listings": ["asked", "old"],
                                 "photos": photos[:1], "forgotten": photos, "zitadel": ["1", "2"]},
                         "one who may come back, and one who did, keep their photos, listings and sign-in")
        self.assertEqual((done["photos_deleted"], done["photos_elsewhere"]), (1, 1))
        self.assertEqual(written, [f"{LEDGER['results_prefix']}{member}.json" for member in ("asked", "old")])
        self.assertEqual({key: done[key] for key in ("due", "erased", "results_written", "failed", "members_waiting",
                                                     "members_returned", "restored", "papers_at_once")},
                         {"due": 2, "erased": 2, "results_written": 2, "failed": 0, "members_waiting": 1,
                          "members_returned": 1, "restored": 1, "papers_at_once": 1})
        self.assertEqual(counts, [done], "one line of counts, and no id")
        done, _asked, _written = run({}, {**order, "erase_now": []})
        self.assertEqual(counts[0]["due"], 0, "a run with nobody to erase says so")
        done, asked, _written = run({}, {**order, "erase_now": []}, refused="no photo was deleted")
        self.assertEqual((done, "forgotten" in asked), ("no photo was deleted", False), "the next run deletes them")
        done, asked, _written = run({}, {**order, "erase_now": []}, unread="the store did not answer")
        self.assertEqual((done, "photos" in asked), ("the store did not answer", False), "no file goes on a guess")

        class Forgetful(FakeS3):
            def put_object(self, **_):
                """A write that says it was done and left nothing."""

        done, _asked, _written = run(answers, order, Forgetful)
        self.assertIn("2 erased member(s) without a result in the ledger", done)
        self.assertEqual(counts[0]["failed"], 2, "a run that fails so says its counts first")
        # The others are done first, then the run fails.
        dark = {**answers, "dark": {"member_id": "dark", "unreadable": True}}
        done, asked, written = run(dark, order)
        self.assertIn("1 member(s) whose ledger did not answer", done)
        self.assertEqual((asked["listings"], len(written)), (["asked", "old"], 2))
        done, _asked, _written = run(answers, {**order, "erase_now": ["back"]})
        self.assertIn("1 of erase_now who came back", done)


if __name__ == "__main__":
    unittest.main()
