"""A collector on AWS runs as its lane says, from its state, and asks nothing when it is not ready
(aws/collect_lane.py).

With the vendor, Secrets Manager, R2 and the publisher replaced:
- which lanes run here: every overlap lane, a handoff lane only while its job is off on the host (a provider
  quota is never spent by two copies);
- a lane's beat is placed where it declares (schedule.py);
- a run's tags carry the lane's role and size class and no time number;
- a run starts from the newest aws/ state, else the newest host/ state, and with neither asks nothing;
- the state goes back as a new object after every run that started its command, a failed one too, and never
  over an earlier key;
- the vendor inert or a source key not placed is NotReady and nothing is asked;
- the outcome is what the command reported, and a command that reported none counts as `changed`, as on the host.

The command is launched as lanes.py's Dagster Pipes launcher would (test_dagster_aws_collectors.py runs that one
with Dagster): its output is the log, and its report is its last `fake-report` line here.
"""

import base64
import configparser
import copy
import datetime
import io
import json
import os
import pathlib
import re
import shlex
import subprocess
import sys
import tarfile
import tempfile
import types
import unittest
from unittest import mock

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
from foundation_dagster import collect_lane  # noqa: E402
from foundation_dagster import contract_judge  # noqa: E402
from foundation_dagster import credential_profiles  # noqa: E402
from foundation_dagster import job_code_version  # noqa: E402
from foundation_dagster import service_redeploy  # noqa: E402
from foundation_dagster import step_failures  # noqa: E402

CONTRACT = collect_lane.contract()
LANES = CONTRACT["collect"]["lanes"]
# The lanes that start at a beat (collectors); a load starts on its inputs (eager).
BEATS = {job_id: lane for job_id, lane in LANES.items()
         if not collect_lane.started_by_inputs(lane) and not lane.get("started_by") == collect_lane.HAND}


class Store:
    """The bucket as a dict, with the calls collect_lane makes."""

    def __init__(self, objects=None):
        self.objects = dict(objects or {})
        self.puts = []

    def get_paginator(self, name):
        assert name == "list_objects_v2"
        store = self

        class Pages:
            def paginate(self, Bucket, Prefix):  # noqa: N803
                yield {"Contents": [{"Key": key} for key in sorted(store.objects) if key.startswith(Prefix)]}

        return Pages()

    def get_object(self, Bucket, Key):  # noqa: N803
        return {"Body": io.BytesIO(self.objects[Key])}

    def put_object(self, Bucket, Key, Body, ContentType, IfNoneMatch):  # noqa: N803
        assert IfNoneMatch == "*" and Key not in self.objects, "a state object is never overwritten"
        self.objects[Key] = Body
        self.puts.append(Key)


def tarball(files):
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:gz") as archive:
        for name, data in files.items():
            info = tarfile.TarInfo(name)
            info.size = len(data)
            archive.addfile(info, io.BytesIO(data))
    return buffer.getvalue()


def files_of(blob):
    with tarfile.open(fileobj=io.BytesIO(blob), mode="r:gz") as archive:
        return {member.name: archive.extractfile(member).read() for member in archive.getmembers() if member.isfile()}


class Vendor:
    def __init__(self, answer=None):
        self.answer = answer or {"account_id": "synthetic", "bucket": "foundation-platform-lakehouse-prod",
                                 "expiration": "2026-11-27T09:00:00Z",
                                 "writer": {"access_key_id": "k", "secret_access_key": "s", "session_token": "t",
                                            "expiration": "2026-11-27T09:00:00Z"},
                                 "reader": None}
        self.calls = []

    def invoke(self, FunctionName, InvocationType, Payload):  # noqa: N803
        self.calls.append((FunctionName, json.loads(Payload)))
        return {"Payload": io.BytesIO(json.dumps(self.answer).encode())}


class Parameters:
    """An SSM client's GetParameters over `values` {name: value}; it records whether each call asked to decrypt."""

    def __init__(self, values):
        self.values, self.decrypted = values, []

    def get_parameters(self, Names, WithDecryption):  # noqa: N803
        self.decrypted.append(WithDecryption)
        return {"Parameters": [{"Name": name, "Value": self.values[name]} for name in Names if name in self.values],
                "InvalidParameters": [name for name in Names if name not in self.values]}


class Secrets:
    class exceptions:  # noqa: N801
        ResourceNotFoundException = KeyError

    def __init__(self, values):
        self.values = values

    def get_secret_value(self, SecretId):  # noqa: N803
        return {"SecretString": self.values[SecretId]}


def secrets_for(*placed):
    foundation = CONTRACT["database"]["foundation"]
    values = {foundation[f"{role}_secret"]: json.dumps({"username": role, "password": "p@ss", "host": "h", "port": 5432,
                                                        "dbname": "foundation"})
              for role in ("runtime", "publisher", "listing_import", "broker_roster")}
    for name in placed:
        values[f"{CONTRACT['tags']['project']}/source/{CONTRACT['collect']['source_secrets'][name]}"] = "a-key"
    return Secrets(values)


REPORT = "fake-report "


def launch_into(log):
    """Stands in for lanes.py's launcher: runs the command, logs its output, and returns the Report of its last
    `fake-report <json>` line (collect_lane.Report's fields), or a failure when it exits non-zero."""
    def launch(argv, env):
        done = subprocess.run(argv, env={**os.environ, **env}, capture_output=True, text=True, check=False)
        lines = done.stdout.splitlines()
        for line in lines:
            log(line)
        if done.returncode:
            return collect_lane.Report(failed=f"exited {done.returncode}")
        reported = [json.loads(line[len(REPORT):]) for line in lines if line.startswith(REPORT)]
        return collect_lane.Report(**(reported[-1] if reported else {}))

    return launch


FAKE = """
import json, os, pathlib, sys
prefix = os.environ["FAKE_PREFIX"]
state = pathlib.Path(os.environ[prefix + "_STATE_DIR"])
seen = (state / "state.json").read_text() if (state / "state.json").exists() else ""
(state / "state.json").write_text(json.dumps({"seen": seen, "run": os.environ.get("FAKE_WORD")}))
print("asked the source")
print("fake-report " + json.dumps({"outcome": os.environ["FAKE_WORD"] or None}))
sys.exit(int(os.environ.get("FAKE_EXIT", "0")))
"""


class Run(unittest.TestCase):
    LANE = "juso_electronic_map"

    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.fake = pathlib.Path(self.scratch.name) / "fake_publisher.py"
        self.fake.write_text(FAKE, encoding="utf-8")
        self.prefix = collect_lane.state_prefix(CONTRACT, self.LANE)
        # As a lane that keeps its state in an object of its own.
        self.contract = copy.deepcopy(CONTRACT)
        del self.contract["collect"]["lanes"][self.LANE]["state"]
        patched = mock.patch.object(collect_lane, "contract", lambda: self.contract)
        patched.start()
        self.addCleanup(patched.stop)

    def tearDown(self):
        self.scratch.cleanup()

    def collect(self, store, word="unchanged", exit_code=0, vendor=None, secrets=None, lane=None, store_factory=None):
        lane = lane or self.LANE
        env = {"FAKE_PREFIX": LANES[lane]["env_prefix"], "FAKE_WORD": word, "FAKE_EXIT": str(exit_code)}
        old = {key: os.environ.get(key) for key in env}
        os.environ.update(env)
        lines = []
        try:
            return collect_lane.collect(lane, "run-1", secrets or secrets_for(*LANES[lane]["secrets"]), Parameters({}),
                                        vendor or Vendor(), lines.append, launch_into(lines.append),
                                        program=[sys.executable, str(self.fake)],
                                        store_factory=store_factory or (lambda credentials: store)), lines
        finally:
            for key, value in old.items():
                if value is None:
                    os.environ.pop(key, None)
                else:
                    os.environ[key] = value

    def test_a_command_that_opens_no_database_is_given_no_address_of_it(self):
        every = secrets_for(*LANES[self.LANE]["secrets"])
        # The database's own secret is not asked for either: here it is not there to be read.
        sources = Secrets({slot: value for slot, value in every.values.items() if "/source/" in slot})
        given = []
        for opens, secrets in ((False, sources), (True, every)):
            self.contract["collect"]["lanes"][self.LANE]["opens_database"] = opens
            collect_lane.collect(self.LANE, "run-1", secrets, Parameters({}), Vendor(), lambda line: None,
                                 lambda argv, env: given.append(env) or collect_lane.Report(outcome="unchanged"),
                                 program=["publisher"], store_factory=lambda credentials: Store())
            self.assertIs("DATABASE_URL" in given[-1], opens)

    def test_with_no_state_at_all_an_overlap_lane_asks_nothing(self):
        self.contract["collect"]["lanes"][self.LANE]["handover"] = collect_lane.OVERLAP
        store = Store()
        with self.assertRaises(collect_lane.NotReady):
            self.collect(store)
        self.assertEqual(store.puts, [])

    def test_with_no_state_at_all_a_lane_with_no_host_copy_starts_empty(self):
        # Owner 2026-12-02: a collector of keyless downloads into content-addressed Bronze may start empty.
        self.assertEqual(LANES[self.LANE]["handover"], collect_lane.NONE)
        store = Store()
        result, lines = self.collect(store)
        self.assertIsNone(result["state_read"])
        self.assertIn("asked the source", lines)
        (written,) = store.puts
        self.assertTrue(written.startswith(f"{self.prefix}aws/"))

    def test_the_first_run_starts_from_the_newest_host_state_and_writes_its_own(self):
        store = Store({f"{self.prefix}host/20261126T000000Z.tar.gz": tarball({"state.json": b"old"}),
                       f"{self.prefix}host/20261127T000000Z.tar.gz": tarball({"state.json": b"newest"})})
        result, lines = self.collect(store)
        self.assertEqual(result["state_read"], f"{self.prefix}host/20261127T000000Z.tar.gz")
        self.assertIn("asked the source", lines)
        (written,) = store.puts
        self.assertTrue(written.startswith(f"{self.prefix}aws/") and written.endswith("-run-1.tar.gz"))
        self.assertEqual(json.loads(files_of(store.objects[written])["state.json"])["seen"], "newest")

    def test_its_own_state_wins_over_the_host_s(self):
        store = Store({f"{self.prefix}host/20261127T090000Z.tar.gz": tarball({"state.json": b"host"}),
                       f"{self.prefix}aws/20261127T000000Z-r0.tar.gz": tarball({"state.json": b"aws"})})
        result, _ = self.collect(store)
        self.assertEqual(result["state_read"], f"{self.prefix}aws/20261127T000000Z-r0.tar.gz")

    def test_a_lane_with_no_host_copy_runs_here_and_starts_from_nothing(self):
        lane = LANES[self.LANE]
        self.assertEqual(lane["handover"], collect_lane.NONE)
        unpaused = {**CONTRACT, "collect": {**CONTRACT["collect"], "lanes": {
            **LANES, self.LANE: {**lane, "paused": False}}}}
        self.assertIn(self.LANE, collect_lane.lanes_here(unpaused))
        prefix = collect_lane.state_prefix(CONTRACT, self.LANE)
        with tempfile.TemporaryDirectory() as into:
            self.assertEqual(collect_lane.restore(Store(), "b", prefix, pathlib.Path(into), collect_lane.NONE),
                             (None, "empty"))
        with self.assertRaises(collect_lane.NotReady), tempfile.TemporaryDirectory() as into:
            collect_lane.restore(Store(), "b", prefix, pathlib.Path(into), collect_lane.OVERLAP)
        self.assertTrue(collect_lane.description(self.LANE, lane))

    def test_the_rtms_lane_writes_its_datasets_and_reads_the_legal_dong_table(self):
        lane = LANES["data_go_kr_rtms_collect"]
        self.assertEqual(lane["write_prefixes"], sorted(
            f"bronze/source=datagokr__{name}/" for name in lane["environment"]["DATASETS"].split(",")))
        self.assertEqual(lane["read_prefixes"], LANES["legal_dong_code_changes"]["write_prefixes"])
        self.assertEqual(lane["secrets"], ["DATA_GO_KR_SERVICE_KEY"])

    def test_a_lane_with_read_prefixes_gets_the_read_keys_and_others_none(self):
        reader = {"access_key_id": "rk", "secret_access_key": "rs", "session_token": "rt"}
        command = collect_lane.credential_process("x", "run-1", "reader")
        env = collect_lane.reader_environment(reader, command)
        self.assertEqual(env["FOUNDATION_PLATFORM_LAKEHOUSE_READER_SESSION_TOKEN"], "rt")
        # W109g: the read pair is renewed as the writer is (2026-12-02 00:23Z, an hour into the ILIS rebuild).
        self.assertEqual(env[collect_lane.READER_CREDENTIAL_PROCESS_ENV], command)
        self.assertEqual(shlex.split(command)[-4:], [collect_lane.CREDENTIAL_PROCESS, "x", "run-1", "reader"])
        self.assertEqual(collect_lane.reader_environment(None, command), {})

    def test_a_run_longer_than_its_keys_saves_its_state_with_fresh_ones(self):
        # 2026-11-27 onbid ran 2 h 12 min on a 1 h key (W101c): the state goes back with keys asked after the run.
        store = Store({f"{self.prefix}host/20261127T000000Z.tar.gz": tarball({"state.json": b"host"})})
        vendor, used = Vendor(), []

        def store_factory(credentials):
            used.append(len(vendor.calls))
            return store

        self.collect(store, vendor=vendor, store_factory=store_factory)
        self.assertEqual(used, [1, 2], "the state is saved with the second vend, made after the run")
        self.assertEqual(len(store.puts), 1)

    def test_a_failed_command_still_saves_its_state_then_fails(self):
        store = Store({f"{self.prefix}aws/20261127T000000Z-r0.tar.gz": tarball({"state.json": b"aws"})})
        with self.assertRaises(collect_lane.RunFailed):
            self.collect(store, word="failed", exit_code=1)
        self.assertEqual(len(store.puts), 1)

    def test_the_run_reads_its_command_s_peak_memory_whichever_launcher_ran_it(self):
        # No launcher measures memory: collect reads it once the launch returns.
        with mock.patch.object(collect_lane.run_usage, "command_usage", lambda: {"peak_rss_kib": 2048, "cpu_seconds": 9.5}):
            result, _ = self.collect(Store())
        self.assertEqual((result["report"].peak_rss_kib, result["report"].cpu_seconds), (2048, 9.5))
        self.assertGreaterEqual(result["report"].disk_mib, result["report"].peak_disk_mib)
        self.assertGreater(result["report"].peak_disk_mib, 0)

    def test_the_outcome_is_what_the_command_reported_and_none_counts_as_changed(self):
        def store():
            return Store({f"{self.prefix}aws/20261127T000000Z-r0.tar.gz": tarball({"state.json": b"aws"})})

        result, _ = self.collect(store(), word="unchanged")
        self.assertEqual(result["outcome"], "unchanged")
        self.assertEqual(result["report"].outcome, "unchanged")
        result, _ = self.collect(store(), word="")
        self.assertEqual(result["outcome"], "changed", "a command that reported no outcome counts as changed, as on the host")

    def test_a_word_no_lane_takes_fails_the_run_with_what_was_reported(self):
        store = Store({f"{self.prefix}aws/20261127T000000Z-r0.tar.gz": tarball({"state.json": b"aws"})})
        with self.assertRaises(collect_lane.RunFailed) as raised:
            self.collect(store, word="failed")
        self.assertEqual(raised.exception.report.outcome, "failed")
        self.assertEqual(len(store.puts), 1)

    def test_inert_vendor_or_an_unplaced_key_asks_nothing(self):
        store = Store({f"{self.prefix}host/20261127T000000Z.tar.gz": tarball({"state.json": b"host"})})
        with self.assertRaises(collect_lane.NotReady):
            self.collect(store, vendor=Vendor({"inert": "r2-mint-token"}))
        lane = "onbid_public_auction_collect"
        store = Store()
        with self.assertRaises(collect_lane.NotReady):
            self.collect(store, secrets=secrets_for(), lane=lane)
        self.assertEqual(store.puts, [])

    def test_a_vendor_refusal_fails_the_run(self):
        with self.assertRaises(collect_lane.RunFailed):
            self.collect(Store(), vendor=Vendor({"refused": "no write prefix"}))


TABLE_LANE = "court_auction_silver"
DECLARATION = {"tables": ["silver.t"], "lanes": {TABLE_LANE: {"select": ["silver.t"]}}}
CATALOG = {"name": "perfectory-lakekeeper-prod"}
CLIENT = {"client_id": "c", "client_secret": "s", "token_uri": "https://issuer/oauth2/token",
          "scope": "lakekeeper-prod/catalog", "catalog_uri": "http://catalog.internal:8181/catalog",
          "warehouse": "foundation-platform-lakehouse-prod"}

NOT_READY = """
import json
waits = "silver.t holds no snapshot yet: its load's first commit comes first"
print("fake-report " + json.dumps({"waiting": waits, "outcome": "waiting"}))
"""


class AFailureIsRetriedInItsRunOnlyWhenARetryCanPass(unittest.TestCase):
    """The lanes' one classification of a failed step (collect_lane.retried_in_run; coordinator 2026-12-11): the
    platform's failures run again in the run, a refusal never does, and a load's own failure waits for failed_again's
    next ask instead of running four more times."""

    def test_each_kind_of_failure(self):
        report = collect_lane.Report
        cases = {
            "an AWS call before the command": (None, True, True),
            "a command not known to have exited": (report(failed="x"), True, True),
            "a command ended by a signal": (report(failed="x", code=-15), True, True),
            # W145: an OOM kill meets the same limit at the same size.
            "a command killed for its memory": (report(failed="x", code=-9), False, False),
            "a command with no room on the disk": (report(failed="x", code=73), False, False),
            "a refusal of the inputs": (report(failed="x", code=collect_lane.REFUSED_EXIT), False, False),
            "a rule that ended the run": (report(outcome=collect_lane.STOPPED), False, False),
            "any other exit": (report(failed="x", code=1), False, True),
        }
        for name, (failed, load, collector) in cases.items():
            with self.subTest(name):
                self.assertEqual(collect_lane.retried_in_run(True, failed), load)
                self.assertEqual(collect_lane.retried_in_run(False, failed), collector)

    def test_the_refusal_is_the_publisher_s_own_exit(self):
        refusal = (PLATFORM / "crates/publisher/foundation-publisher-core/src/refusal.rs").read_text(encoding="utf-8")
        self.assertIn(f"pub const REFUSED_EXIT_CODE: i32 = {collect_lane.REFUSED_EXIT};", refusal)
        for name, part in (("Memory", "memory"), ("Disk", "ephemeral_storage_gib")):
            [code] = re.findall(rf"Self::{name} => (\d+),", refusal)
            self.assertEqual(step_failures.SHORT_OF[int(code)], part)


def with_the_tables_at(catalog):
    """The contract with its tables at `catalog`, whichever it names today."""
    held = collect_lane.contract()
    return mock.patch.object(collect_lane, "contract", lambda: {**held, "lakehouse": {**held["lakehouse"], "catalog": catalog}})


class ATableStateLane(unittest.TestCase):
    """W109e (the first Lakekeeper switch): a collector whose state is its table in the catalog."""

    @with_the_tables_at("lakekeeper")
    def test_its_catalog_client_comes_from_its_own_parameters_with_the_catalog_s_address(self):
        name = CATALOG["name"]
        values = {**{f"/{name}/principal/{TABLE_LANE}/{field}": CLIENT[field] for field in ("client_id", "client_secret")},
                  **{f"/{name}/catalog/{field}": CLIENT[field] for field in ("token_uri", "scope", "catalog_uri", "warehouse")}}
        parameters = Parameters(values)
        env = collect_lane.catalog_client(parameters, TABLE_LANE, DECLARATION, CATALOG)
        self.assertEqual(parameters.decrypted, [True], "one GetParameters, the secret decrypted")
        self.assertEqual(env["FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER"], "iceberg_rest")
        self.assertEqual(env["FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_URI"], CLIENT["catalog_uri"])
        self.assertEqual(env["FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_CLIENT_SECRET"], CLIENT["client_secret"])
        self.assertEqual(env["FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_CLIENT_SCOPE"], CLIENT["scope"])
        # The checks' reader principal, which a contract check by hand reads as, is no lane and has one.
        reader = collect_lane.contract()["checks"]["catalog_principal"]
        held = {name.replace(f"/{TABLE_LANE}/", f"/{reader}/"): value for name, value in values.items()}
        self.assertEqual(collect_lane.catalog_client(Parameters(held), reader, DECLARATION, CATALOG), env)
        # A lane the declaration grants nothing holds no client, so the publisher stays on its own catalog.
        self.assertEqual(collect_lane.catalog_client(Parameters({}), "pension_workplace_collect", DECLARATION, CATALOG), {})
        # A field not there yet (an apply that has not written it) asks nothing and names it, never its value.
        del values[f"/{name}/principal/{TABLE_LANE}/client_secret"]
        with self.assertRaises(collect_lane.NotReady) as raised:
            collect_lane.catalog_client(Parameters(values), TABLE_LANE, DECLARATION, CATALOG)
        self.assertIn("client_secret", str(raised.exception))

    def test_with_the_tables_at_glue_a_lane_asks_for_no_client_and_is_told_where_they_are(self):
        contract, parameters = collect_lane.contract(), Parameters({})
        with with_the_tables_at("glue"):
            told = {who: collect_lane.run_catalog_client(parameters, who)
                    for who in (TABLE_LANE, contract["checks"]["catalog_principal"], "pension_workplace_collect")}
        self.assertEqual(parameters.decrypted, [], "its task's role is all it is known by")
        client = collect_lane.glue_client(contract)
        self.assertEqual(client[collect_lane.env_name("LAKEHOUSE_CATALOG_PROVIDER")], "aws_glue")
        self.assertEqual(told, {TABLE_LANE: client, contract["checks"]["catalog_principal"]: client, "pension_workplace_collect": {}})

    def test_the_generated_declaration_grants_the_switched_lanes_as_decided(self):
        # The load writes both tables (the sale notices, W109e; the ILIS notices, W109f); a collector that reads what
        # it collected from Bronze itself holds no grant.
        declared = collect_lane.lakekeeper_declaration()
        attempt = "silver.industrial_land_sale_notice_fetch_attempt"
        sale = sorted([attempt, "silver.industrial_land_sale_notice_attachment"])
        detail = "silver.industrial_complex_notice_detail"
        ilis = sorted([detail, "silver.industrial_complex_notice_attachment"])
        # The move adds 59 tables; these four stay as decided.
        self.assertLessEqual(set(sale + ilis), set(declared["tables"]))
        # Each versioned table is granted with its current table.
        def kept(*tables):
            return sorted({*tables, *(f"{table}__current" for table in tables)})

        for source in ("factoryon", "ilis", "kicox"):
            self.assertNotIn(f"industrial_land_sale_notice_{source}_collect", declared["lanes"])
        # A load also selects the code tables its contract step reads (declared_definitions CHECK_READS).
        codes = ["silver.legal_dong_code", "silver.legal_dong_code_change"]
        self.assertEqual(declared["lanes"]["industrial_land_sale_notice_silver"], {"write": kept(*sale), "select": codes})
        self.assertNotIn("industrial_complex_notice_collect", declared["lanes"])
        self.assertEqual(declared["lanes"]["industrial_complex_notice_silver"], {"write": kept(*ilis), "select": codes})
        for job_id in declared["lanes"]:
            self.assertEqual(LANES[job_id].get("state"), collect_lane.TABLE_STATE, job_id)

    def test_it_keeps_no_state_object_and_a_command_that_waits_asks_nothing(self):
        with tempfile.TemporaryDirectory() as scratch:
            fake = pathlib.Path(scratch) / "fake.py"
            fake.write_text(NOT_READY, encoding="utf-8")
            store = Store()
            old = collect_lane.catalog_client
            collect_lane.catalog_client = lambda client, job_id, *rest: {}
            try:
                with self.assertRaises(collect_lane.NotReady) as raised:
                    collect_lane.collect(TABLE_LANE, "run-1", secrets_for(), Parameters({}), Vendor(), [].append, launch_into([].append),
                                         program=[sys.executable, str(fake)], store_factory=lambda credentials: store)
            finally:
                collect_lane.catalog_client = old
            self.assertIn("silver.t holds no snapshot yet", str(raised.exception))
            self.assertEqual(raised.exception.report.outcome, "waiting", "the command's report goes with it")
            self.assertEqual(store.puts, [], "no state object is read or written for a table-state lane")


VWORLD = "vworld_parcel_edition"
LOGIN_FIELDS = {"username": "synthetic-user", "password": 'p@ss "word" {}'}


def login(value):
    return base64.b64encode(json.dumps(value).encode("utf-8")).decode("ascii")


def vworld_secrets(value):
    secrets = secrets_for()
    slot = CONTRACT["collect"]["source_secrets"]["VWORLD_LOGIN"]
    secrets.values[f"{CONTRACT['tags']['project']}/source/{slot}"] = value
    return secrets


FAKE_LOGIN = """
import os
assert os.environ["FOUNDATION_PLATFORM_VWORLD_USERNAME"] == "synthetic-user", "username"
assert os.environ["FOUNDATION_PLATFORM_VWORLD_PASSWORD"] == 'p@ss "word" {}', "password"
assert "VWORLD_LOGIN" not in os.environ, "the slot's name is not an environment variable"
print("fake-report " + '{"outcome": "unchanged"}')
"""


class ALedgerStateLane(unittest.TestCase):
    """W101c 2026-12-02: the V-World parcel edition lane keeps no state object, and its login slot holds two values."""

    def test_the_login_reaches_the_canonical_names_and_no_state_object_is_read_or_written(self):
        with tempfile.TemporaryDirectory() as scratch:
            fake = pathlib.Path(scratch) / "fake.py"
            fake.write_text(FAKE_LOGIN, encoding="utf-8")
            store = Store()
            lines = []
            result = collect_lane.collect(VWORLD, "run-1", vworld_secrets(login(LOGIN_FIELDS)), Parameters({}), Vendor(), lines.append,
                                          launch_into(lines.append), program=[sys.executable, str(fake)],
                                          store_factory=lambda credentials: store)
        self.assertEqual(result["outcome"], "unchanged", lines)
        self.assertEqual((result["state_read"], result["state_written"]), (None, None))
        self.assertEqual(store.puts, [], "the lane starts from the ledger and its accepted editions, never a state object")
        self.assertEqual(LANES[VWORLD]["state"], collect_lane.LEDGER_STATE)

    def test_a_slot_not_in_its_form_asks_nothing_and_names_no_value(self):
        for value in ("not base64 at all", login(["synthetic-user"]), login({"username": "synthetic-user"}),
                      login({"username": "synthetic-user", "password": " "})):
            with self.assertRaises(collect_lane.NotReady) as raised:
                collect_lane.source_keys(vworld_secrets(value), CONTRACT, LANES[VWORLD])
            self.assertIn("vworld-dataset-login", str(raised.exception))
            self.assertNotIn("synthetic-user", str(raised.exception))
        self.assertEqual(collect_lane.source_keys(vworld_secrets(login(LOGIN_FIELDS)), CONTRACT, LANES[VWORLD]),
                         {"FOUNDATION_PLATFORM_VWORLD_USERNAME": "synthetic-user",
                          "FOUNDATION_PLATFORM_VWORLD_PASSWORD": LOGIN_FIELDS["password"]})


class WhatBronzeLacks(unittest.TestCase):
    """On AWS, a source is late when a listed file Bronze lacks is older than the lane's bound; an
    undated one is the oldest; a plan that reported nothing is late as a whole (definitions.unfetched_result)."""

    NOW = datetime.datetime(2099, 6, 10, 12, tzinfo=datetime.timezone.utc)

    @staticmethod
    def source(*files):
        dates = [listed for _, listed, _, _ in files]
        return {"files": len(files), "bytes": sum(size for _, _, size, _ in files),
                "oldest_listed": None if None in dates else min(dates),
                "lacking": [{"release": release, "listed": listed, "bytes": size, "task": task}
                            for release, listed, size, task in files]}

    def test_only_what_is_older_than_the_bound_is_late(self):
        summary = {"unfetched": {
            "vworldkr__old": self.source(("20991231DS99999-1-20990607", "2099-06-07", 4, False),
                                         ("20991231DS99999-2-20990609", "2099-06-09", 5, False)),
            "vworldkr__new": self.source(("20991231DS99999-3-20990608", "2099-06-08", 3, False)),
            "vworldkr__undated": self.source(("20991231DS99999-4-undated", None, 1, False))}}
        late = collect_lane.unfetched_late(summary, 72, self.NOW)
        self.assertEqual(late, {"vworldkr__old": {"files": 1, "bytes": 4, "oldest_listed": "2099-06-07"},
                                "vworldkr__undated": {"files": 1, "bytes": 1, "oldest_listed": None}})

    def test_a_file_a_run_is_fetching_is_that_runs(self):
        """W123m: the RAON backlog an attended run was collecting failed every daily plan. A file whose partition a
        run fetches (a RAON archive's with the task's prefix) is not late; once that run fails it is again."""
        summary = {"unfetched": {"vworldkr__x": self.source(
            ("20991231DS99999-1-20990101", "2099-01-01", 7, True),
            ("20991231DS99999-2-20990102", "2099-01-02", 9, False))}}
        fetching = {"raon-20991231DS99999-1-20990101", "20991231DS99999-2-20990102"}
        self.assertEqual(collect_lane.unfetched_late(summary, 72, self.NOW, fetching, "raon-"), {})
        # The archive's release without its partition's prefix is not its partition.
        late = collect_lane.unfetched_late(summary, 72, self.NOW, {"20991231DS99999-1-20990101"}, "raon-")
        self.assertEqual(late, {"vworldkr__x": {"files": 2, "bytes": 16, "oldest_listed": "2099-01-01"}})

    def test_nothing_lacking_is_not_late_and_no_report_is(self):
        self.assertEqual(collect_lane.unfetched_late({"unfetched": {}}, 72, self.NOW), {})
        self.assertIsNone(collect_lane.unfetched_late({"files": []}, 72, self.NOW))
        self.assertIsNone(collect_lane.unfetched_late(None, 72, self.NOW))

    def test_the_sweep_states_the_host_s_bound_and_no_other_lane_does(self):
        bounds = {job_id: collect_lane.unfetched_within_hours(lane) for job_id, lane in LANES.items()
                  if collect_lane.unfetched_within_hours(lane)}
        self.assertEqual(bounds, {"vworld_dataset_sweep": 72})
        self.assertTrue(LANES["vworld_dataset_sweep"]["files"]["unfetched_within_hours_reason"])


class TheLaneAsDeclared(unittest.TestCase):
    def test_a_lane_is_told_the_disk_its_job_declares(self):
        # On the task's own disk the stage spills into what is free past it.
        jobs = {"aws_jobs": [{"id": "a", "disk_max": "8G"}, {"id": "b"}, {"id": "c", "disk_max": "512M"}]}
        self.assertEqual(collect_lane.disk_environment("a", jobs), {collect_lane.DISK_MAX_ENV: str(8 << 30)})
        self.assertEqual(collect_lane.disk_environment("c", jobs), {collect_lane.DISK_MAX_ENV: str(512 << 20)})
        self.assertEqual(collect_lane.disk_environment("b", jobs), {})
        with self.assertRaises(ValueError):
            collect_lane.disk_environment("a", {"aws_jobs": [{"id": "a", "disk_max": "8 GB"}]})
        # Every lane's job reads, and the one name is the stage's (duckdb_parquet_stage::DISK_MAX_ENV).
        for job_id in LANES:
            collect_lane.disk_environment(job_id)
        stage = (PLATFORM / "crates" / "publisher" / "foundation-publisher-silver" / "src" /
                 "duckdb_parquet_stage.rs").read_text(encoding="utf-8")
        self.assertIn("pub const DISK_MAX_ENV: &str = foundation_shared_kernel::settings::names::"
                      f"{collect_lane.DISK_MAX_ENV.removeprefix('FOUNDATION_PLATFORM_')};", stage)

    def test_a_lane_s_hour_is_priced_at_every_size_it_starts(self):
        """The ceilings on a run's time and the approved plan's stop both read this price: each task size the contract
        gives a lane, wherever in its entry, and the size its run's tags ask ECS for (2026-12-23: the map tile bakes'
        4 vCPU task was priced at the 0.25 vCPU task that waits for it)."""
        price = CONTRACT["checks"]["code_changed"]

        def sizes(entry):
            nested = [size for value in entry.values() if isinstance(value, dict) for size in sizes(value)]
            return [(entry["cpu"], entry["memory"]), *nested] if "cpu" in entry else nested

        for job_id, lane in LANES.items():
            with self.subTest(lane=job_id):
                tags = collect_lane.run_tags(CONTRACT, job_id, lane)
                started = [(int(tags["ecs/cpu"]), int(tags["ecs/memory"])), *sizes(lane)]
                usd = sum(cpu / 1024 * price["vcpu_hour_usd"] + memory / 1024 * price["gb_hour_usd"] for cpu, memory in started)
                usd += sum(each["hourly_usd"] for each in lane.get("restored_databases", {}).values())
                self.assertAlmostEqual(collect_lane.hourly_usd(CONTRACT, job_id), usd)

    def test_every_tile_run_has_a_ceiling_at_its_own_cost(self):
        for job_id, lane in LANES.items():
            if "tiles" in lane:
                with self.subTest(lane=job_id):
                    seconds = int(collect_lane.run_tags(CONTRACT, job_id, lane)["dagster/max_runtime"])
                    self.assertEqual(seconds, collect_lane.run_seconds(CONTRACT, job_id, lane["tiles"]["max_cost_usd"]))
                    self.assertGreater(seconds, 2400, "longer than the longest merge, 36 minutes (2026-12-16)")

    def test_a_lanes_task_disk_holds_what_its_job_declares(self):
        # On the task's own disk DuckDB spills into what is free past the files its
        # job declares (disk_max) and bounds the spill itself (max_temp_directory_size). That the disk holds those files
        # is decided here, from the lane's size and its job, not measured again when the stage opens: a second measure
        # raced the first (run 6db916b9, 2026-12-10). Fargate's own disk is 20 GiB unless the size says more.
        fargate_default_gib = 20
        short = {}
        for job_id, lane in LANES.items():
            declared = collect_lane.disk_environment(job_id).get(collect_lane.DISK_MAX_ENV)
            size = CONTRACT["collect"]["size_classes"][lane["size"]]
            disk = size.get("ephemeral_storage_gib", fargate_default_gib) << 30
            if declared is not None and int(declared) >= disk:
                short[job_id] = (lane["size"], disk, int(declared))
        self.assertEqual(short, {})

    def test_what_a_command_is_is_said_once_and_of_no_lane(self):
        """SSOT item 35: a command's prefix and whether it opens the database are in collect.commands; no lane states
        either, no command is left over, and a lane one of whose commands is not there is refused."""
        raw = json.loads(collect_lane.CONTRACT.read_text(encoding="utf-8"))["collect"]
        folders = json.loads(collect_lane.FOLDERS.read_text(encoding="utf-8"))["lanes"]
        self.assertEqual(set(raw["lanes"]) & set(folders), set(), "a lane its dataset's folder makes is said there alone")
        raw["lanes"].update(folders)
        commands = raw["commands"]
        self.assertEqual([job_id for job_id, lane in raw["lanes"].items() if {"env_prefix", "opens_database"} & set(lane)], [])
        run = {job_id: {lane["command"], *([lane["files"]["command"]] if "files" in lane else [])}
               for job_id, lane in raw["lanes"].items()}
        self.assertEqual(set(commands), set().union(*run.values()))
        for job_id, lane in LANES.items():
            self.assertEqual(lane["env_prefix"], commands[lane["command"]]["env_prefix"])
            self.assertIs(lane["opens_database"], any(commands[each]["opens_database"] for each in run[job_id]), job_id)
        said = {"run-it": {"env_prefix": "X", "opens_database": False}}
        for lane in ({"command": "run-nothing"}, {"command": "run-it", "files": {"command": "run-nothing"}}):
            with mock.patch.object(collect_lane.json, "loads", return_value={
                    "collect": {"commands": said, "lanes": {"x": lane}}, "lanes": {}}), \
                    self.assertRaisesRegex(KeyError, "run-nothing"):
                collect_lane.contract({"aws_jobs": []})

    def test_a_paused_lane_runs_nowhere_and_says_why(self):
        """the Bronze epoch pauses onbid's handoff lane while its host job stays off."""
        for job_id, lane in LANES.items():
            self.assertIs(type(lane.get("paused", False)), bool, job_id)
            self.assertEqual(bool(lane.get("paused")), bool(lane.get("paused_reason")), job_id)
        platform = json.loads(json.dumps(CONTRACT))
        first = sorted(platform["collect"]["lanes"])[0]
        platform["collect"]["lanes"][first]["paused"] = True
        self.assertNotIn(first, collect_lane.lanes_here(platform))

    def test_every_lane_s_beat_is_placed_where_it_declares(self):
        for job_id, lane in BEATS.items():
            cron, timezone = collect_lane.beat(lane)
            self.assertEqual(len(cron.split()), 5, job_id)
            self.assertEqual(timezone, lane["beat"].get("window", {}).get("timezone", "UTC"), job_id)

    def test_the_legal_dong_collector_is_held_fresh_to_the_crosswalk_s_age(self):
        # Coordinator 2026-12-02: the HUB exports' crosswalk no longer reads the collector's private
        # state; the collector's own asset fails when no run confirmed the code table within projection.max_age_days.
        source = json.loads((collect_lane.PLATFORM_ROOT / "datasets/sources/code-go-kr/code-go-kr-legal-dong.contract.json").read_text(
            encoding="utf-8"))
        self.assertEqual(collect_lane.freshness_days(LANES["legal_dong_code_changes"]),
                         source["projection"]["max_age_days"])
        for job_id, lane in LANES.items():
            if "freshness" in lane:
                self.assertFalse(collect_lane.started_by_inputs(lane), f"{job_id}: a load has no freshness of its own")
        self.assertIsNone(collect_lane.freshness_days(LANES["court_auction_collect"]))
        # A pointer to anything but a whole number of days is refused.
        with self.assertRaises(ValueError):
            collect_lane.freshness_days({"freshness": "@datasets/sources/code-go-kr/code-go-kr-legal-dong.contract.json#/projection"})

    def test_every_beat_is_daily_onbid_s_with_the_loss_the_owner_accepted(self):
        for job_id, lane in BEATS.items():
            minute, hour, *rest = collect_lane.beat(lane)[0].split()
            self.assertTrue(minute.isdigit() and hour.isdigit() and rest == ["*", "*", "*"], job_id)
        onbid = LANES["onbid_public_auction_collect"]
        self.assertIn("12 of 2,227 (0.54 %)", onbid["beat"]["reason"])

    def test_an_attended_run_verifies_the_sido_its_tag_names_and_no_other_tag_reaches_its_command(self):
        lane = {"env_prefix": "X"}
        self.assertEqual(collect_lane.attended_environment(lane, {collect_lane.VERIFY_SIDO_TAG: " 99 "}),
                         {"X_VERIFY_SIDO": "99"})
        self.assertEqual(collect_lane.attended_environment(lane, {collect_lane.VERIFY_SIDO_TAG: "  "}), {})
        self.assertEqual(collect_lane.attended_environment(lane, {"dagster/priority": "5"}), {})

    def test_the_rt_lane_s_code_version_is_its_derivation_s_texts_and_moves_with_the_address_key(self):
        # Coordinator 2026-12-10 (msg_8b2e04e71312): the 실거래 lane's version hashes the texts it derives rows with,
        # the rt_address_key macro among them, and no shared text, so another lane's change re-derives nothing here.
        # Its entry's texts and the CODE_VERSION of the shared placement that holds the macro.
        found = collect_lane.code_versions.parts(collect_lane.PLATFORM_ROOT, LANES["rt_molit_real_transaction_silver"])
        placement = "crates/publisher/foundation-publisher-silver/src/real_transaction_placement_stage.rs"
        self.assertIn("CREATE OR REPLACE MACRO rt_address_key",
                      (collect_lane.PLATFORM_ROOT / placement).read_text(encoding="utf-8"))
        self.assertIn(placement, found["declared"])
        for path in found["entry"]:
            self.assertNotIn("silver_load_", path, "the shared plan and commit are not the lane's derivation")
        self.assertRegex(collect_lane.code_version(LANES["rt_molit_real_transaction_silver"]), r"^[0-9a-f]{64}$")

    def test_the_run_tags_are_the_lane_s_role_and_size_and_no_time_number(self):
        for job_id, lane in LANES.items():
            tags = collect_lane.run_tags(CONTRACT, job_id, lane)
            size = CONTRACT["collect"]["size_classes"][lane["size"]]
            self.assertEqual((tags["ecs/cpu"], tags["ecs/memory"]), (str(size["cpu"]), str(size["memory"])))
            self.assertEqual(tags.get("ecs/ephemeral_storage"),
                             str(size["ephemeral_storage_gib"]) if "ephemeral_storage_gib" in size else None)
            role = json.loads(tags["ecs/task_overrides"])["taskRoleArn"]
            self.assertTrue(role.endswith(f":role{CONTRACT['ecs']['run_role_path']}{collect_lane.lane_role_name(CONTRACT, lane)}"))
            # A lane's kind is its job's group, a label of its runs (dagster.yaml has no tag limit): a
            # load started by its inputs is a Silver or a Gold build.
            expected = {"silver", "gold"} if collect_lane.started_by_inputs(lane) else {"collect"}
            self.assertIn(tags[collect_lane.KIND_TAG], expected, job_id)
            # A tile lane is held to its cost (test_every_tile_run_has_a_ceiling_at_its_own_cost), a lane approved to
            # rebuild to its approved one.
            if "tiles" not in lane and job_id not in CONTRACT["checks"]["code_changed"]["approved"]:
                self.assertFalse([tag for tag in tags if "runtime" in tag or "timeout" in tag], job_id)
            # No lane carries retry tags. Its failed step is retried in the run by
            # the lanes' one RetryPolicy (collect.step_retry), and Dagster's run retries take only a dead worker.
            self.assertFalse([tag for tag in tags if "retr" in tag], job_id)

    def test_a_size_with_its_own_disk_asks_the_launcher_for_it(self):
        # The parcel boundary load stages one sido (about 2.4 GB) and four ZIPs at a time.
        platform = json.loads(json.dumps(CONTRACT))
        lane = dict(next(iter(LANES.values())), size="xlarge")
        tags = collect_lane.run_tags(platform, next(iter(LANES)), lane)
        xlarge = platform["collect"]["size_classes"]["xlarge"]
        self.assertEqual((tags["ecs/cpu"], tags["ecs/memory"], tags["ecs/ephemeral_storage"]),
                         (str(xlarge["cpu"]), str(xlarge["memory"]), str(xlarge["ephemeral_storage_gib"])))
        # Fargate ARM: 4 vCPU takes 8 to 30 GB, and a task's disk is 21 to 200 GiB.
        self.assertTrue(8192 <= xlarge["memory"] <= 30720 and 21 <= xlarge["ephemeral_storage_gib"] <= 200)

    def test_a_load_starts_on_the_lanes_that_produce_its_inputs_and_has_no_beat(self):
        # Silver and Gold are eager(); the producers are read from the graph, never listed.
        lane = LANES["industrial_land_sale_notice_silver"]
        self.assertTrue(collect_lane.started_by_inputs(lane))
        self.assertNotIn("beat", lane)
        self.assertEqual(collect_lane.producers("industrial_land_sale_notice_silver"),
                         ["industrial_land_sale_notice_factoryon_collect", "industrial_land_sale_notice_ilis_collect",
                          "industrial_land_sale_notice_kicox_collect"])

    def test_a_load_starts_on_the_collector_that_writes_the_bronze_it_reads(self):
        # W147 2026-12-16: the graph draws a source's Bronze and Silver as one node, so the load and its collector carry
        # the same edge; the contract's prefixes say which collector writes what the load reads, whichever is paused now.
        platform = json.loads(json.dumps(CONTRACT))
        for lane in platform["collect"]["lanes"].values():
            lane.pop("paused", None)
        for load, collector in (("legal_dong_code_snapshot_silver", "legal_dong_code_changes"),
                                ("onbid_public_auction_silver", "onbid_public_auction_collect"),
                                ("parcel_number_change_history_silver", "parcel_number_change_history"),
                                ("rt_molit_real_transaction_silver", "data_go_kr_rtms_collect")):
            with self.subTest(load=load):
                self.assertIn(collector, collect_lane.producers(load, platform))
        self.assertIsNone(collect_lane.load_cycle())

    def test_every_lane_refreshes_its_keys_through_the_sdk_whatever_its_run_time(self):
        # One platform time limit for every lane: the publisher asks the vendor again before the
        # keys expire, so no lane's run time can outlive them (the SDK side: r2/credential_tests.rs).
        work = pathlib.Path(tempfile.gettempdir()) / "w"
        keys = {name: "k" for name in CONTRACT["collect"]["source_secrets"]}
        for job_id, lane in LANES.items():
            command = collect_lane.credential_process(job_id, "run-1")
            reading = collect_lane.credential_process(job_id, "run-1", "reader")
            answer = {**Vendor().answer, "reader": Vendor().answer["writer"]}
            env = collect_lane.environment(lane, answer, "postgres://x", keys, work, command, reading)
            self.assertEqual(env[collect_lane.CREDENTIAL_PROCESS_ENV], command, job_id)
            self.assertEqual(shlex.split(command)[-4:], [collect_lane.CREDENTIAL_PROCESS, job_id, "run-1", "writer"])
            # A pair the publisher holds is always one it can renew (lakehouse_catalog::refuse_static_keys).
            self.assertEqual(env[collect_lane.READER_CREDENTIAL_PROCESS_ENV], reading, job_id)
        self.assertTrue(collect_lane.CREDENTIAL_PROCESS_ENV.startswith("FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_"))

    def test_the_command_prints_the_writer_keys_as_credential_process_json(self):
        self.assertEqual(collect_lane.credential_process_answer(Vendor().answer),
                         {"Version": 1, "AccessKeyId": "k", "SecretAccessKey": "s", "SessionToken": "t",
                          "Expiration": "2026-11-27T09:00:00Z"})
        answer = {**Vendor().answer, "reader": {"access_key_id": "rk", "secret_access_key": "rs", "session_token": "rt",
                                                "expiration": "2026-11-27T09:00:00Z"}}
        self.assertEqual(collect_lane.credential_process_answer(answer, "reader")["AccessKeyId"], "rk")
        with self.assertRaises(ValueError):
            collect_lane.credential_process("x", "run-1", "admin")

    def test_the_environment_carries_the_session_token_and_no_host_path(self):
        lane = LANES["onbid_public_auction_collect"]
        work = pathlib.Path(tempfile.gettempdir()) / "w"
        env = collect_lane.environment(lane, Vendor().answer, "postgres://x", {"DATA_GO_KR_SERVICE_KEY": "k"}, work,
                                       "refresh")
        self.assertEqual(env["FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SESSION_TOKEN"], "t")
        self.assertEqual(env["FOUNDATION_PLATFORM_RUN_USAGE"], "1", "measured as the host copy is measured")
        # The version a build records is its lane's, given by the run, never computed by the binary.
        self.assertEqual(env[collect_lane.CODE_VERSION_ENV], collect_lane.code_version(lane))
        inbox = collect_lane.environment({**lane, "work_dirs": ["BASE_INBOX"]}, Vendor().answer, "postgres://x", {}, work, "refresh")
        self.assertEqual(inbox[f"{lane['env_prefix']}_BASE_INBOX"], str(work / "base_inbox"))
        self.assertFalse([value for value in env.values() if value.startswith(("/var/lib", "/etc/foundation", "/data/"))])

    def test_a_blank_environment_value_is_left_unset(self):
        # settings::non_blank refuses a blank value; the index lane's SIDO is blank for every 시도 (run 50962319826).
        lane = {**LANES["search_name_index_sync"], "environment": {"SIDO": "", "URL": "http://x"}}
        env = collect_lane.environment(lane, Vendor().answer, "postgres://x", {}, pathlib.Path(tempfile.gettempdir()),
                                       "refresh")
        self.assertNotIn(f"{lane['env_prefix']}_SIDO", env)
        self.assertEqual(env[f"{lane['env_prefix']}_URL"], "http://x")

    def test_the_titles_load_is_the_silver_refresh_in_its_lane_s_own_directories(self):
        # W101d: the HUB titles load is run-silver-refresh for one lane. The publisher keeps its state
        # under <prefix>_OUTPUT_DIR (silver_refresh.rs STATE_ROOT_ENV) and its DuckDB stage in a work dir
        # (duckdb_release.rs DUCKDB_ROOT_ENV), never a host path; the root switch (S) unpaused it with its Lakekeeper table.
        lane = LANES["silver_refresh_building_register_titles"]
        work = pathlib.Path(tempfile.gettempdir()) / "w"
        env = collect_lane.environment(lane, Vendor().answer, "postgres://x", {}, work, "refresh")
        self.assertEqual(env["FOUNDATION_PLATFORM_SILVER_REFRESH_LANE"], "building-register-titles")
        self.assertEqual(env["FOUNDATION_PLATFORM_SILVER_REFRESH_OUTPUT_DIR"], str(work / "output"))
        self.assertEqual(env["FOUNDATION_PLATFORM_SILVER_REFRESH_DUCKDB_ROOT"], str(work / "duckdb_root"))
        self.assertNotIn("FOUNDATION_PLATFORM_SILVER_REFRESH_RELEASE_ROOT", env)
        self.assertFalse([value for value in env.values() if value.startswith(("/var/lib", "/etc/foundation", "/data/"))])
        refresh = (PLATFORM / "crates/publisher/foundation-publisher-silver/src/remote_lakehouse_job/silver_refresh.rs"
                   ).read_text(encoding="utf-8")
        self.assertIn('"FOUNDATION_PLATFORM_SILVER_REFRESH_OUTPUT_DIR"', refresh)
        self.assertEqual((lane["command"], lane["handover"], lane["started_by"]), ("run-silver-refresh", "none", "inputs"))
        self.assertNotIn("paused", lane)
        self.assertIn("silver_refresh_building_register_titles", collect_lane.lanes_here())
        self.assertNotIn("enabled", collect_lane.job("silver_refresh_building_register_titles"), "it has no host copy")

    def test_a_build_records_its_asset_s_version_and_a_task_the_one_its_run_gave_it(self):
        # The version comes from the baked file where the run is; a lane's task runs in an image without
        # it (the tile tools'), so its run passes the version (task_lane.version_environment) and the task uses it.
        lane = LANES["silver_refresh_building_register_titles"]
        work = pathlib.Path(tempfile.gettempdir()) / "w"
        env = collect_lane.environment(lane, Vendor().answer, "postgres://x", {}, work, "refresh")
        self.assertEqual(env[collect_lane.CODE_VERSION_ENV], collect_lane.code_version(lane))
        with mock.patch.dict(os.environ, {collect_lane.CODE_VERSION_ENV: "given"}), \
                mock.patch.object(collect_lane, "code_version", side_effect=AssertionError("the task computes none")):
            env = collect_lane.environment(lane, Vendor().answer, "postgres://x", {}, work, "refresh")
        self.assertEqual(env[collect_lane.CODE_VERSION_ENV], "given")

    def test_a_release_file_a_command_reads_is_passed_by_its_path_under_the_platform_root(self):
        # The transactions' source contract: the release's file (the binary does not compile it in).
        lane = LANES["rt_molit_real_transaction_silver"]
        env = collect_lane.environment(lane, Vendor().answer, "postgres://x", {}, pathlib.Path(tempfile.gettempdir()),
                                       "refresh")
        contract = pathlib.Path(env[f"{lane['env_prefix']}_SOURCE_CONTRACT"])
        self.assertEqual(contract, collect_lane.PLATFORM_ROOT / lane["platform_files"]["SOURCE_CONTRACT"])
        # ...and the code location's image carries it (W121: the pairing rules were in the release, not the image).
        dockerfile = (collect_lane.PLATFORM_ROOT / "orchestration" / "deploy" / "Dockerfile.aws").read_text("utf-8")
        copied = [source for line in dockerfile.replace("\\\n", " ").splitlines()
                  if line.startswith("COPY ") and "--from=" not in line for source in line.split()[1:-1]]
        for source in copied:  # W121: a literal "\n" in a COPY list failed only in the image build
            self.assertTrue((collect_lane.PLATFORM_ROOT / source).exists(), f"Dockerfile.aws copies no {source}")
        for job_id, declared in LANES.items():
            for name, entry in declared.get("platform_files", {}).items():
                relative, pointer = job_code_version.split(entry)
                self.assertTrue((collect_lane.PLATFORM_ROOT / relative).is_file(), f"{job_id} {name}")
                if pointer is not None:  # a part of a contract that holds several: it is there
                    job_code_version.resolve(json.loads((collect_lane.PLATFORM_ROOT / relative).read_text("utf-8")),
                                             pointer)
                self.assertTrue(any(relative == source or relative.startswith(source.rstrip("/") + "/")
                                    for source in copied), f"{job_id} {name}: Dockerfile.aws does not copy {relative}")


# The publisher's `lakehouse-query`: DESCRIBE answers the columns in FAKE_COLUMNS, at snapshot 7; the table checks'
# queries (table_health.py) no groups, no shared key and no renumbered 시도; every other query a count of none. It records the catalog client it was given, never a value.
# It answers in the file the caller names and logs on its stdout, as the publisher does (answers_file.rs).
QUERY = r"""
import json, os, sys
columns = os.environ["FAKE_COLUMNS"].split(",")
held = sorted(name for name in os.environ if name.startswith("FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_"))
open(os.environ["FAKE_SEEN"], "a").write(json.dumps({"argv": sys.argv[1:], "client": held,
    "work": bool(os.environ.get("FOUNDATION_PLATFORM_LAKEHOUSE_QUERY_WORK"))}) + "\n")
answers = open(sys.argv[sys.argv.index("--answers") + 1], "w")
for line in sys.stdin:
    query = json.loads(line)
    sql = query["sql"]
    if sql.startswith("DESCRIBE"):
        rows = [{"column_name": name} for name in columns]
    elif " AS grp" in sql or " AS old" in sql:
        rows = []
    elif sql.startswith("SELECT count(*) AS keys"):
        rows = [{"keys": 0, "rows": 0, "sample": "[]"}]
    else:
        rows = [{"total": 0}]
    print('[Metrics] 120 {"query.total_time": 0.5}')
    answers.write(json.dumps({"table": query["table"], "snapshot_id": 7, "rows": rows}) + "\n")
answers.close()
"""


class AContractCheckedLoad(unittest.TestCase):
    """W109f: a load lane's switched tables are judged against their data contracts (contract_judge.py), through the lane's catalog
    client and the publisher's `lakehouse-query`, enforced (ERROR) from the first run."""

    TABLE = "silver.industrial_land_sale_notice_fetch_attempt"
    LOAD = "industrial_land_sale_notice_silver"

    def judge(self, columns):
        import os
        contract = contract_judge.contract_of(collect_lane.CONTRACTS / f"{self.TABLE}.odcs.yaml")[1]
        names = [prop["name"] for prop in contract["properties"]]
        with tempfile.TemporaryDirectory() as scratch:
            fake, seen = pathlib.Path(scratch) / "query.py", pathlib.Path(scratch) / "seen.jsonl"
            fake.write_text(QUERY, encoding="utf-8")
            os.environ.update({"FAKE_COLUMNS": ",".join(columns(names)), "FAKE_SEEN": str(seen)})
            old = collect_lane.catalog_client
            collect_lane.catalog_client = lambda client, job_id, *rest: {
                "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_CLIENT_ID": job_id}
            try:
                found = collect_lane.contract_checks(self.LOAD, [self.TABLE], Parameters({}), lambda wanted: {},
                                                     program=[sys.executable, str(fake)])
            finally:
                collect_lane.catalog_client = old
                for name in ("FAKE_COLUMNS", "FAKE_SEEN"):
                    os.environ.pop(name)
            calls = [json.loads(line) for line in seen.read_text(encoding="utf-8").splitlines()]
        return found, calls

    def test_a_query_its_task_is_too_small_for_says_so(self):
        with mock.patch.object(collect_lane, "catalog_client", lambda *_: {}), \
                self.assertRaises(collect_lane.RunFailed) as failed:
            collect_lane.contract_checks(self.LOAD, [self.TABLE], Parameters({}), lambda wanted: {},
                                         program=[sys.executable, "-c", "raise SystemExit(137)"])
        self.assertEqual(failed.exception.report.code, 137)

    def test_every_column_present_passes_through_the_lane_s_client(self):
        found, calls = self.judge(lambda names: names)
        self.assertEqual([(table, check, passed, severity) for table, check, passed, severity, _ in found
                          if check == "contract_columns_present"], [(self.TABLE, "contract_columns_present", True, "ERROR")])
        # The checks every table carries pass on a table that lost nothing.
        health = {check: passed for _, check, passed, _, _ in found if check != "contract_columns_present"}
        self.assertTrue(health and all(health.values()), health)
        self.assertIn("contract_rows_by_sido", health)
        argv = calls[0].pop("argv")
        self.assertEqual(argv[:2], ["lakehouse-query", "--answers"], "the answers go to the file the lane names")
        self.assertEqual(calls[0], {"work": True, "client": ["FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_CLIENT_ID"]})

    def test_a_missing_column_fails_at_error(self):
        found, _ = self.judge(lambda names: names[1:])
        ((table, check, passed, severity, metadata),) = [item for item in found if item[1] == "contract_columns_present"]
        self.assertEqual((check, passed, severity), ("contract_columns_present", False, "ERROR"))
        self.assertEqual(metadata["missing_columns"], "notice_source")

    def test_the_region_rule_waits_for_the_code_tables_on_the_catalog(self):
        self.assertFalse(collect_lane.region_rule_here({"tables": ["silver.t"]}))
        self.assertTrue(collect_lane.region_rule_here({"tables": ["silver.legal_dong_code", "silver.legal_dong_code_change"]}))


class TheRunsListOfTables(unittest.TestCase):
    """W109f: a lane's run carries the tables its job names in the pipeline graph (both ends of its edges), and the
    publisher refuses any other at the catalog's one load path, so a read the graph does not declare fails its first
    run. A lane whose job reads no table gets an empty list, which is still a list: `none`, for a setting is never
    blank (W126f)."""

    def test_a_lane_s_tables_are_its_job_s_edges(self):
        # Each versioned table with its current table, which the commit keeps with it; a load also
        # names the code tables its contract step reads (declared_definitions CHECK_READS).
        self.assertEqual(collect_lane.job_tables("industrial_land_sale_notice_silver"),
                         ["silver.industrial_land_sale_notice_attachment",
                          "silver.industrial_land_sale_notice_attachment__current",
                          "silver.industrial_land_sale_notice_fetch_attempt",
                          "silver.industrial_land_sale_notice_fetch_attempt__current",
                          "silver.legal_dong_code", "silver.legal_dong_code_change"])
        self.assertEqual(collect_lane.job_tables("pension_workplace_collect"), [])
        self.assertEqual(collect_lane.job_tables("data_go_kr_rtms_collect"), [], "a lane with no host job names none")

    def test_a_list_of_no_table_is_written_none_and_no_setting_is_blank(self):
        self.assertEqual(collect_lane.tables_setting("pension_workplace_collect"), "none")
        self.assertEqual(collect_lane.tables_setting("industrial_land_sale_notice_silver"),
                         "silver.industrial_land_sale_notice_attachment,silver.industrial_land_sale_notice_attachment__current,"
                         "silver.industrial_land_sale_notice_fetch_attempt,silver.industrial_land_sale_notice_fetch_attempt__current,"
                         "silver.legal_dong_code,silver.legal_dong_code_change")
        self.assertEqual(collect_lane.unblank({"FOUNDATION_PLATFORM_X": "1", "OTHER": ""}),
                         {"FOUNDATION_PLATFORM_X": "1", "OTHER": ""})
        for blank in ("", "  ", None):
            with self.assertRaisesRegex(ValueError, "FOUNDATION_PLATFORM_X"):
                collect_lane.unblank({"FOUNDATION_PLATFORM_X": blank})

    def test_every_lane_s_grants_are_inside_its_list(self):
        # The Lakekeeper grants are generated from the same edges, so the two can never disagree.
        declared = collect_lane.lakekeeper_declaration()
        for job_id, grants in declared["lanes"].items():
            tables = set(collect_lane.job_tables(job_id))
            self.assertLessEqual(set().union(*grants.values()), tables, job_id)


class TheRootFileDataInOverlap(unittest.TestCase):
    """W109g (root switch PR-A): the data.go.kr files the root's two host jobs collect have AWS lanes, Bronze only,
    under the ids of the two collection jobs split out of their cycles. They were in overlap, starting from the host
    copy's published state; since 2026-12-02 (owner: go now) they have no host copy and may start
    empty, and their jobs are AWS-only (`aws_jobs`)."""

    def test_the_shared_lane_asks_exactly_the_files_the_host_cycle_asks(self):
        # The host cycle collected every file that names no own_job; the lane names the same files.
        files = json.loads((collect_lane.PLATFORM_ROOT / "datasets/sources/data-go-kr-file-data/data-go-kr-file-data.contract.json")
                           .read_text(encoding="utf-8"))["files"]
        lanes = collect_lane.contract()["collect"]["lanes"]
        # A file with a collection lane of its own is that lane's.
        host = sorted(slug for slug, entry in files.items() if "own_job" not in entry and f"{slug}_collect" not in lanes)
        self.assertEqual(sorted(lanes["data_go_kr_file_data_collect"]["environment"]["DATASETS"].split(",")), host)
        self.assertEqual(sorted(lanes["data_go_kr_file_data_collect"]["write_prefixes"]),
                         sorted(f"bronze/source=datagokr__{slug}/" for slug in host))
        self.assertEqual(lanes["registered_factory_collect"]["environment"]["DATASETS"], "registered_factory")
        for lane in ("data_go_kr_file_data_collect", "registered_factory_collect"):
            self.assertEqual(lanes[lane]["handover"], collect_lane.NONE)
            self.assertIn(lane, collect_lane.lanes_here())
            self.assertIn(lane, {job["id"] for job in collect_lane.jobs()["aws_jobs"]}, f"{lane} is AWS-only")


class EveryJobRunsSomewhere(unittest.TestCase):
    """W134, coordinator 2026-12-10: 17 jobs once had no AWS lane and stopped with nothing failing. Every job is an AWS
    lane's (SSOT 19); a paused lane counts only with its reason."""

    def test_no_job_runs_nowhere(self):
        self.assertEqual(collect_lane.runs_nowhere(), {})

    def test_a_job_without_a_lane_is_named_and_a_reasoned_pause_counts(self):
        job_list = {"aws_jobs": [{"id": job_id, "pipeline_graph_edges": []}
                                             for job_id in ("laned", "lost", "held", "hushed")]}
        lanes = {"laned": {"handover": "none"},
                 "held": {"handover": "none", "paused": True, "paused_reason": "the Bronze epoch"},
                 "hushed": {"handover": "none", "paused": True}}
        nowhere = collect_lane.runs_nowhere({"collect": {"lanes": lanes}}, job_list)
        self.assertEqual(nowhere, {"lost": "no AWS lane", "hushed": "paused with no paused_reason"})


class ProducersByBronze(unittest.TestCase):
    """W121 and W101c 2026-12-02: a load lane starts after the collector lanes that land the Bronze it reads, at a
    source group only where the slugs their edges name meet (job_specs.feeds_through, the host's own rule)."""

    def test_a_load_starts_only_from_the_lanes_that_land_its_bronze(self):
        edges = [{"id": "parcel-collection-to-source-v", "from": "parcel-collection", "to": "source-v",
                  "relation": "schedules", "source_slugs": ["vworldkr__parcel"]},
                 {"id": "daily-sweep-to-source-v", "from": "daily-sweep", "to": "source-v", "relation": "schedules"},
                 {"id": "source-v-to-silver-parcels", "from": "source-v", "to": "silver-parcels", "relation": "feeds",
                  "source_slugs": ["vworldkr__parcel"]},
                 {"id": "source-v-to-silver-zoning", "from": "source-v", "to": "silver-zoning", "relation": "feeds",
                  "source_slugs": ["vworldkr__zoning"]}]
        graph = {"nodes": [{"id": "source-v", "type": "source_group"}], "edges": edges}
        job_list = {"aws_jobs": [{"id": job_id, "dagster_group": "collect", "pipeline_graph_edges": [edge]}
                                             for job_id, edge in (("parcel_collect", edges[0]["id"]),
                                                                  ("sweep", edges[1]["id"]),
                                                                  ("parcels_load", edges[2]["id"]),
                                                                  ("zoning_load", edges[3]["id"]))]}
        platform = {"collect": {"lanes": {
            "parcel_collect": {"handover": "none"}, "sweep": {"handover": "none"},
            "parcels_load": {"handover": "none", "started_by": "inputs"},
            "zoning_load": {"handover": "none", "started_by": "inputs"}}}}
        with tempfile.TemporaryDirectory() as scratch:
            path = pathlib.Path(scratch) / "graph.json"
            path.write_text(json.dumps(graph), encoding="utf-8")
            with mock.patch.object(collect_lane, "GRAPH", path):
                self.assertEqual(collect_lane.producers("parcels_load", platform, job_list), ["parcel_collect", "sweep"])
                self.assertEqual(collect_lane.producers("zoning_load", platform, job_list), ["sweep"])



class LoadsAfterLoads(unittest.TestCase):
    """W135, coordinator 2026-12-09: a load lane starts after the load lanes that write the tables it reads, from the
    declaration's write grants (each table's one owner), not beside them on their collectors' change; a cycle of them
    is a contract error that names the lanes, unless one side reads at a pinned snapshot (`pinned_reads`)."""

    @staticmethod
    def world(pinned=None):
        job_list = {"aws_jobs": [{"id": job_id, "dagster_group": "silver", "pipeline_graph_edges": []}
                                             for job_id in ("a_load", "b_load", "c_load")]}
        lanes = {job_id: {"handover": "none", "started_by": "inputs"} for job_id in ("a_load", "b_load", "c_load")}
        if pinned:
            lanes["a_load"]["pinned_reads"] = pinned
        declaration = {"lanes": {"a_load": {"select": ["gold.c"], "write": ["silver.a"]},
                                 "b_load": {"select": ["silver.a"], "write": ["gold.b"]},
                                 "c_load": {"select": ["gold.b", "silver.a"], "write": ["gold.c"]}}}
        return {"collect": {"lanes": lanes}}, job_list, declaration

    def producers(self, job_id, world, graph=None):
        platform, job_list, declaration = world
        with tempfile.TemporaryDirectory() as scratch:
            path = pathlib.Path(scratch) / "graph.json"
            path.write_text(json.dumps(graph or {"nodes": [], "edges": []}), encoding="utf-8")
            with mock.patch.object(collect_lane, "GRAPH", path):
                return (collect_lane.producers(job_id, platform, job_list, declaration),
                        collect_lane.load_cycle(platform, job_list, declaration))

    def test_a_load_follows_the_loads_it_reads_and_a_cycle_is_named(self):
        self.assertEqual(self.producers("c_load", self.world()), (["a_load", "b_load"], ["a_load", "c_load", "a_load"]))

    def test_a_pinned_read_is_not_an_input_and_breaks_the_cycle(self):
        pinned = {"gold.c": "reads the snapshot its rows were made over"}
        self.assertEqual(self.producers("a_load", self.world(pinned)), ([], None))
        self.assertEqual(self.producers("c_load", self.world(pinned))[0], ["a_load", "b_load"])

    def test_a_load_follows_the_loads_whose_files_it_reads(self):
        # No table says that the lane which puts an edition in service reads what the others wrote of it.
        platform, job_list, declaration = self.world({"gold.c": "reads the snapshot its rows were made over"})
        lanes = platform["collect"]["lanes"]
        lanes["a_load"]["read_prefixes"] = ["serving/parcel/"]
        lanes["b_load"]["write_prefixes"] = ["serving/edition.json", "serving/parcel/"]
        lanes["c_load"]["write_prefixes"] = ["serving/parcel-number/"]
        self.assertEqual(self.producers("a_load", (platform, job_list, declaration)),
                         (["b_load"], ["a_load", "b_load", "a_load"]))

    def test_a_table_only_a_check_reads_is_not_an_input_and_breaks_the_cycle(self):
        # W134, coordinator 2026-12-10: the boundary load's region rule reads the code tables the pairing writes, and
        # the pairing reads the boundaries. A table the lane reads only along a `validates` edge is granted (its
        # check reads it) but is no input; a disabled edge is not carried at all.
        platform, job_list, declaration = self.world()
        job_list["aws_jobs"][0]["pipeline_graph_edges"] = ["gold-c-to-silver-a"]
        graph = {"nodes": [{"id": "gold-c", "type": "gold_table", "table_name": "gold.c"},
                           {"id": "silver-a", "type": "silver_table", "table_name": "silver.a"}],
                 "edges": [{"id": "gold-c-to-silver-a", "from": "gold-c", "to": "silver-a", "relation": "validates",
                            "status": "implemented"}]}
        self.assertEqual(self.producers("a_load", (platform, job_list, declaration), graph), ([], None))
        graph["edges"][0].update(relation="feeds")
        self.assertEqual(self.producers("a_load", (platform, job_list, declaration), graph),
                         (["c_load"], ["a_load", "c_load", "a_load"]))

    def test_the_real_boundary_load_is_granted_the_code_tables_its_check_reads_but_does_not_wait_for_them(self):
        declaration = collect_lane.lakekeeper_declaration()
        lane = collect_lane.contract()["collect"]["lanes"]["parcel_boundaries_silver"]
        codes = {"silver.legal_dong_code", "silver.legal_dong_code_change"}
        self.assertLessEqual(codes, set(declaration["lanes"]["parcel_boundaries_silver"]["select"]))
        self.assertFalse(codes & set(collect_lane.input_tables("parcel_boundaries_silver", lane, declaration)))

    def test_the_real_lanes_have_no_cycle_and_a_gold_build_follows_its_silver_loads(self):
        self.assertIsNone(collect_lane.load_cycle())
        self.assertLessEqual({"silver_refresh_land_ownership", "gold_place_id_versions_build"},
                             set(collect_lane.producers("gold_parcel_real_transaction_versions_build")))

    def test_no_load_above_the_place_release_places_its_rows_by_the_edition_it_chooses(self):
        # Above the release such a load would read the edition before, and every edition would wait for its source before
        # it is registered. The 읍면동 boundaries alone read it there: for the lots a code of that edition held.
        above, todo = set(), ["gold_place_id_versions_build"]
        while todo:
            new = set(collect_lane.producers(todo.pop())) - above
            above |= new
            todo += new
        self.assertIn("parcel_registry", above)
        granted = collect_lane.lakekeeper_declaration()["lanes"]
        self.assertEqual({job_id for job_id in above if "gold.place_id_registry" in granted.get(job_id, {}).get("select", [])},
                         {"admin_boundary_release"})

    def test_an_anchors_edge_is_a_pinned_read_of_the_lane_that_carries_it(self):
        # An `anchors` edge is no dependency in the observer (observe_assets.feedback_edges): it is only true of a read
        # its lane makes at a recorded snapshot, never at the head (W135).
        graph = json.loads(collect_lane.GRAPH.read_text(encoding="utf-8"))
        tables = {node["id"]: node.get("table_name") for node in graph["nodes"]}
        anchors = {edge["id"]: edge for edge in graph["edges"] if edge.get("relation") == "anchors"}
        carried = {edge_id: job["id"] for job in collect_lane.jobs().get("aws_jobs", [])
                   for edge_id in job["pipeline_graph_edges"] if edge_id in anchors}
        self.assertEqual(set(carried), set(anchors), "every anchors edge is an AWS lane's")
        for edge_id, job_id in carried.items():
            with self.subTest(edge=edge_id):
                self.assertIn(tables[anchors[edge_id]["from"]], LANES[job_id].get("pinned_reads", {}))

    def test_a_pinned_read_is_a_select_grant_with_a_reason(self):
        declaration = collect_lane.lakekeeper_declaration()
        for job_id, lane in LANES.items():
            for table, reason in lane.get("pinned_reads", {}).items():
                with self.subTest(lane=job_id, table=table):
                    self.assertIn(table, declaration["lanes"].get(job_id, {}).get("select", []))
                    self.assertTrue(reason.strip())


class ADeclaredRebuild(unittest.TestCase):
    """the reconciler starts a table's rebuild on a branch
    in the apply that declares it; the id is in the code version of the table's asset, so Dagster runs its lane, which
    loads the branch, and its contract step publishes it."""

    DECLARATION = {"lanes": {"writer": {"write": ["silver.a_rebuilt_table", "silver.kept"], "select": ["silver.read"]},
                             "reader": {"select": ["silver.a_rebuilt_table"]}}}

    def test_only_the_lane_that_writes_a_rebuilt_table_sees_its_branch(self):
        with mock.patch.object(collect_lane, "rebuilds", return_value={"silver.a_rebuilt_table": "2099-01-01",
                                                                      "silver.other": "2099-01-02"}):
            self.assertEqual(collect_lane.rebuild_branches("writer", self.DECLARATION),
                             {"silver.a_rebuilt_table": "rebuild-2099-01-01"})
            self.assertEqual(collect_lane.rebuild_setting("writer", self.DECLARATION),
                             "silver.a_rebuilt_table=rebuild-2099-01-01")
            self.assertEqual(collect_lane.rebuild_setting("reader", self.DECLARATION), "none",
                             "a reader of the table reads main")
            self.assertEqual(collect_lane.rebuild_setting("unknown", self.DECLARATION), "none")

    def test_the_publish_gets_the_lane_s_rebuilds_and_one_its_audit_refused_is_not_asked_again(self):
        seen, answers = [], [(0, ""), (collect_lane.REFUSED_EXIT, "it holds no row"), (1, "no answer")]

        def run(argv, **kwargs):
            seen.append((argv, kwargs["env"][collect_lane.REBUILD_BRANCHES_ENV]))
            code, said = answers.pop(0)
            return types.SimpleNamespace(returncode=code, stdout="", stderr=said)

        def settle():
            return collect_lane.settle_candidates("writer", "silver.kept=candidate-r", True, None, program="publisher", run=run)

        with mock.patch.object(collect_lane, "rebuilds", return_value={"silver.a_rebuilt_table": "2099-01-01"}), \
                mock.patch.object(collect_lane, "lakekeeper_declaration", return_value=self.DECLARATION), \
                mock.patch.object(collect_lane, "disk_environment", return_value={}), \
                mock.patch.object(collect_lane, "catalog_client", return_value={}):
            self.assertEqual(settle(), [])
            for said, retried in (("it holds no row", False), ("no answer", True)):
                with self.assertRaisesRegex(collect_lane.RunFailed, said) as raised:
                    settle()
                self.assertEqual(collect_lane.retried_in_run(False, raised.exception.report), retried)
        self.assertEqual(seen, [(["publisher", "lakehouse-candidate-publish"], "silver.a_rebuilt_table=rebuild-2099-01-01")] * 3)

    def test_a_load_writes_a_candidate_of_each_table_it_is_judged_on(self):
        lanes = collect_lane.contract()["collect"]["lanes"]
        load = "gold_parcel_marker_versions_build"
        self.assertEqual(collect_lane.candidate_setting(load, "run-1"), "gold.parcel_marker=candidate-run-1",
                         "its current table follows once that is published")
        written = collect_lane.lakekeeper_declaration()["lanes"]
        for job_id, lane in lanes.items():
            judged = collect_lane.judged_tables(job_id, lane)
            self.assertEqual(set(written.get(job_id, {}).get("write", [])) if collect_lane.started_by_inputs(lane) else set(),
                             {name for table in judged for name in (table, f"{table}__current")
                              if name in written[job_id]["write"]}, job_id)
        collector = next(job_id for job_id, lane in lanes.items() if not collect_lane.started_by_inputs(lane))
        self.assertEqual(collect_lane.candidate_setting(collector, "run-1"), collect_lane.NO_TABLES)

    def test_the_candidates_are_published_or_discarded_as_the_contract_says(self):
        seen = []

        def run(argv, **kwargs):
            seen.append((argv[1], kwargs["env"][collect_lane.CANDIDATE_BRANCHES_ENV], kwargs.get("timeout"),
                         kwargs["env"].get(collect_lane.DISK_MAX_ENV), kwargs["env"].get("APPROVED")))
            return types.SimpleNamespace(returncode=0, stdout='a log line\n{"published": {"table": "silver.x", "head": 7}}\n',
                                         stderr="")

        def refused(_argv, **_kwargs):
            return types.SimpleNamespace(returncode=1, stdout="", stderr="main moved")

        def settle(candidates, passed, run):
            return collect_lane.settle_candidates("writer", candidates, passed, None, {"APPROVED": "ok"}, program="publisher",
                                                  run=run)

        with mock.patch.object(collect_lane, "lakekeeper_declaration", return_value=self.DECLARATION), \
                mock.patch.object(collect_lane, "disk_environment", return_value={collect_lane.DISK_MAX_ENV: "8"}), \
                mock.patch.object(collect_lane, "catalog_client", return_value={}):
            self.assertEqual(settle("silver.x=candidate-r", True, run), [{"published": {"table": "silver.x", "head": 7}}])
            settle("silver.x=candidate-r", False, run)
            self.assertEqual(settle(collect_lane.NO_TABLES, True, refused), [], "no table to settle")
            with self.assertRaisesRegex(collect_lane.RunFailed, "main moved"):
                settle("silver.x=candidate-r", True, refused)
        # Both bring the current tables along, a first build as long as the run may take.
        self.assertEqual(seen, [("lakehouse-candidate-publish", "silver.x=candidate-r", None, "8", "ok"),
                                ("lakehouse-candidate-discard", "silver.x=candidate-r", None, "8", "ok")])

    def test_its_id_gives_the_table_s_asset_a_new_code_version(self):
        lane = collect_lane.contract()["collect"]["lanes"]["gold_parcel_marker_versions_build"]
        version = collect_lane.code_version(lane)
        self.assertRegex(version, r"^[0-9a-f]{64}$")
        rebuilt = collect_lane.code_version(lane, rebuild="2099-01-01")
        self.assertRegex(rebuilt, r"^[0-9a-f]{64}$")
        self.assertNotIn(rebuilt, (version, collect_lane.code_version(lane, rebuild="2099-01-02")))

    def test_the_rebuilds_are_the_prod_contract_s(self):
        catalog = json.loads(collect_lane.LAKEKEEPER_CONTRACT.read_text(encoding="utf-8"))
        self.assertEqual(collect_lane.rebuilds(), catalog["reconciler"]["rebuild"])

    def test_the_asset_and_the_re_derivation_read_one_version(self):
        """W121g: the spec counted the rebuild and the re-derivation's judgment did not, so a rebuilt table's lane
        would re-derive on every run (its last materialization's version never equal to the one it compared)."""
        lane = collect_lane.contract()["collect"]["lanes"]["gold_parcel_marker_versions_build"]
        table = types.SimpleNamespace(path=["iceberg", "silver", "a_rebuilt_table"])
        bronze = types.SimpleNamespace(path=["bronze", "silver", "a_rebuilt_table"])
        with mock.patch.object(collect_lane, "rebuilds", return_value={"silver.a_rebuilt_table": "2099-01-01"}):
            self.assertEqual(collect_lane.asset_code_version(lane, table),
                             collect_lane.code_version(lane, rebuild="2099-01-01"))
            self.assertEqual(collect_lane.asset_code_version(lane, bronze), collect_lane.code_version(lane))
        source = (collect_lane.PLATFORM_ROOT / "orchestration" / "foundation_dagster" / "lanes.py").read_text(
            encoding="utf-8")
        self.assertNotIn("collect_lane.code_version(", source, "both read collect_lane.asset_code_version")
        sections = collect_lane.contract()["collect"]["lanes"]["land_sections_sync"]
        energy = types.SimpleNamespace(path=["collect", "land_sections_sync", "energy"])
        self.assertEqual(collect_lane.asset_code_version(sections, energy),
                         collect_lane.code_version({**sections, "section": "energy"}))
        self.assertNotEqual(collect_lane.asset_code_version(sections, energy), collect_lane.code_version(sections))
        # A table of a run of several has its own, and the one of its current rows has the same but for a rebuild.
        family = collect_lane.contract()["collect"]["lanes"]["silver_refresh_hub_lane_family"]
        with mock.patch.object(collect_lane, "rebuilds", return_value={}):
            zone, parking, now = (
                collect_lane.asset_code_version(family, types.SimpleNamespace(path=["iceberg", "silver", name]))
                for name in ("building_permit_district_zone", "housing_permit_parking",
                             "building_permit_district_zone__current"))
        self.assertEqual(zone, now)
        self.assertNotEqual(zone, parking)
        # The spec, the re-derivation, and a lane by edition's editions (lane_code_version, W144: a rebuilt table lists
        # every edition again) read the one version.
        self.assertEqual(source.count("collect_lane.asset_code_version("), 3)


class ALaneWithAPlaceInTheWorkStoreGetsIt(unittest.TestCase):
    def test_only_such_a_lane_gets_the_bucket_and_region(self):
        platform = collect_lane.contract()
        lanes = platform["collect"]["lanes"]
        store = {"FOUNDATION_PLATFORM_WORK_BUCKET": platform["collect"]["work_store"]["bucket"],
                 "FOUNDATION_PLATFORM_WORK_REGION": platform["region"]}
        # A handoff between two steps, the closed list, a tile lane's pieces.
        for name in ("silver_refresh_land_ownership", "public_closing", "parcel_tile_bake"):
            self.assertEqual(collect_lane.work_environment(platform, lanes[name]), store, name)
        self.assertEqual(collect_lane.work_environment(platform, lanes["court_auction_collect"]), {})


if __name__ == "__main__":
    unittest.main()


class ARunsMemoryIsRecordedBesideItsTasks(unittest.TestCase):
    """Every AWS run records its command's peak resident memory beside its size class's memory, and a run at 80% of it
    is near its limit: a lane's size is read from its runs, not set by hand."""

    def test_the_peak_is_set_beside_the_size_class_and_named_near_the_limit(self):
        platform = {"collect": {"size_classes": {"xlarge": {"cpu": 4096, "memory": 16384}}}}
        lane = {"size": "xlarge"}
        fits = collect_lane.Report(outcome="changed", peak_rss_kib=10 * 1024 * 1024, cpu_seconds=71.5,
                                   peak_disk_mib=9000, disk_mib=50000)
        self.assertEqual(collect_lane.memory_facts(platform, lane, fits),
                         {"peak_rss_mib": 10240, "task_memory_mib": 16384, "near_memory_limit": False,
                          "cpu_seconds": 71.5, "peak_disk_mib": 9000, "task_disk_mib": 50000})
        near = collect_lane.Report(failed="exit 137", code=137, peak_rss_kib=14 * 1024 * 1024)
        self.assertTrue(collect_lane.memory_facts(platform, lane, near)["near_memory_limit"])
        self.assertEqual(collect_lane.memory_facts(platform, lane, collect_lane.Report()), {})
        self.assertEqual(collect_lane.memory_facts(platform, lane, None), {})

    def test_a_command_in_a_task_of_its_own_is_set_beside_that_task(self):
        platform = {"collect": {"size_classes": {"small": {"cpu": 256, "memory": 1024}}}}
        warned = []
        report = collect_lane.Report(outcome="changed", peak_rss_kib=14 * 1024 * 1024, memory_mib=16384)
        facts = collect_lane.memory_facts(platform, {"size": "small"}, report, warned.append, "tiles")
        self.assertEqual(facts, {"peak_rss_mib": 14336, "task_memory_mib": 16384, "near_memory_limit": True,
                                 "cpu_seconds": None, "peak_disk_mib": None, "task_disk_mib": None})
        self.assertEqual(len(warned), 1)
        self.assertIn("tiles", warned[0])

    def test_a_task_lane_answer_carries_its_task_s_peak(self):
        from foundation_dagster import task_lane

        one = task_lane.answer("x", [{"outcome": "changed", "seconds": 1.0, "ran": True, "summary": {},
                                      "peak_rss_kib": 2048, "cpu_seconds": 3.0, "peak_disk_mib": 700}], 4096)
        self.assertEqual((one["report"].peak_rss_kib, one["report"].memory_mib), (2048, 4096))
        self.assertEqual((one["report"].cpu_seconds, one["report"].peak_disk_mib), (3.0, 700))

    def test_every_size_class_names_its_memory(self):
        sizes = collect_lane.contract()["collect"]["size_classes"]
        self.assertTrue(sizes)
        for name, size in sizes.items():
            self.assertIsInstance(size["memory"], int, name)


class TheReadersProfile(unittest.TestCase):
    """DuckDB renews a lane's read keys by the name of a profile that holds its credential command."""

    def test_the_command_is_a_named_profile_and_none_is_the_default(self):
        with tempfile.TemporaryDirectory() as work:
            self.assertEqual(credential_profiles.environment(work, None, "NAME"), {}, "a lane with no read keys")
            given = credential_profiles.environment(work, "python 'a b' reader", "NAME")
            profiles = configparser.RawConfigParser()
            profiles.read(given["AWS_CONFIG_FILE"], encoding="utf-8")
        name = f"profile {given['NAME']}"
        self.assertEqual(profiles.sections(), [name])
        self.assertEqual(profiles[name]["credential_process"], "python 'a b' reader")


class ARunThatChangedNamesRedeploysItsService(unittest.TestCase):
    def setUp(self):
        self.platform = collect_lane.contract()
        self.lane = self.platform["collect"]["lanes"]["search_name_index_sync"]
        self.calls = []
        self.ecs = types.SimpleNamespace(update_service=lambda **call: self.calls.append(call))

    def test_changed_names_start_the_data_apis_new_deployment(self):
        report = collect_lane.Report(outcome="changed", summary={"copy": "serving/data-api/28/parcels-ab.duckdb", "upserted": 1})
        service = service_redeploy.after(self.platform, self.lane, report, self.ecs)
        self.assertEqual(service, self.platform["data_api"]["service"]["name"])
        self.assertEqual(self.calls, [{"cluster": self.platform["ecs"]["cluster"], "service": service,
                                       "forceNewDeployment": True}])

    def test_changed_names_restart_every_task_too(self):
        # Each task holds its own engine and the lane's URL reaches one (coordinator 2026-12-22: the data API scales
        # out), so a run that changed names restarts them all, and each init indexes every name again.
        for summary in ({"copy": None, "upserted": 3, "deleted": 0}, {"copy": None, "upserted": 0, "deleted": 1}):
            self.calls.clear()
            report = collect_lane.Report(outcome="changed", summary=summary)
            self.assertEqual(service_redeploy.after(self.platform, self.lane, report, self.ecs),
                             self.platform["data_api"]["service"]["name"], summary)
            self.assertEqual(len(self.calls), 1, summary)

    def test_a_new_copy_alone_or_no_redeploy_asks_nothing(self):
        # A running task takes a newer copy itself (foundation-data-api copy.rs, coordinator 2026-12-22).
        for left in (None, "serving/data-api/28/parcels-ab.duckdb"):
            report = collect_lane.Report(outcome="changed", summary={"copy": left, "upserted": 0, "deleted": 0})
            self.assertIsNone(service_redeploy.after(self.platform, self.lane, report, self.ecs))

    def test_the_run_s_engine_is_the_release_the_task_serves_with(self):
        image = self.platform["data_api"]["engine_image"]
        environment = collect_lane.contract_value(self.lane["environment"]["ENGINE_IMAGE"])
        dockerfile = (collect_lane.PLATFORM_ROOT / "orchestration/deploy/Dockerfile.aws").read_text(encoding="utf-8")
        self.assertEqual(environment, image)
        self.assertEqual(dockerfile.count(f"COPY --from={image}@sha256:"), 2, "the engine and its loader, of that image")
        self.assertEqual(dockerfile.count("COPY --from=getmeili/meilisearch:"), 2)
        other = self.platform["collect"]["lanes"]["legal_dong_code_current"]
        copied = collect_lane.Report(outcome="changed", summary={"copy": "x"})
        self.assertIsNone(service_redeploy.after(self.platform, other, copied, self.ecs))
        self.assertEqual(self.calls, [])
