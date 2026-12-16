"""The ledgers that move by dump and restore (config/ledger-dumps.contract.json, W130): the host dumps each once with its
counts (scripts/ops/ledger-dump-export.sh), the AWS one-off fetches the export a stack names (ledger_dump.py) and
restores it with the ledger's SQL: the identity ledger re-links the owner and compares the counts (owner D2 2026-12-08;
root ADR-0644 2026-12-09 addendum; infra/aws/identity-ledger.tf), the audit chain closes the host's epoch and compares
the counts and the events' hash (W130 P3 with W136; infra/aws/audit-ledger.tf). Nothing runs before a window names an
export."""

import hashlib
import io
import json
import pathlib
import re
import sys
import tempfile
import unittest

import aws_stack
from aws_stack import body, references, statements

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "orchestration" / "dagster" / "aws"))
import collect_lane  # noqa: E402
import ledger_dump  # noqa: E402

EXPORT_SCRIPT = PLATFORM / "scripts" / "ops" / "ledger-dump-export.sh"
BRONZE_EXPORT = PLATFORM / "scripts" / "ops" / "bronze-ledger-export.sh"
TABLES = tuple(ledger_dump.ledgers()["identity-ledger"]["tables"])
RESTORE_SQL = PLATFORM / "infra" / "aws" / "identity-ledger-restore.sql"
MIGRATIONS = PLATFORM.parent / "identity-platform" / "migrations"
NAME = "2026-12-09-identity-ledger"
DUMP = b"PGDMP\x01\x0e"
DIGEST = hashlib.sha256(DUMP).hexdigest()
COUNTS = {"staff": 1, "staff_role": 1, "service_principal": 4, "service_capability_grant_record": 4, "outbox_event": 1}


class NoSuchKey(Exception):
    pass


class Store:
    def __init__(self, objects):
        self.objects = objects
        self.read = []

    def get_object(self, Bucket, Key):  # noqa: N803
        self.read.append((Bucket, Key))
        if Key not in self.objects:
            raise NoSuchKey(Key)
        return {"Body": io.BytesIO(self.objects[Key])}


class Vendor:
    def __init__(self):
        self.calls = []

    def invoke(self, FunctionName, InvocationType, Payload):  # noqa: N803
        self.calls.append(FunctionName)
        answer = {"bucket": "lakehouse", "account_id": "a", "reader": {"access_key_id": "rk", "secret_access_key": "rs",
                                                                         "session_token": "rt"}}
        return {"Payload": io.BytesIO(json.dumps(answer).encode())}


def export(counts=None, dump=DUMP, first_form=False):
    prefix = collect_lane.LEDGER_EXPORTS
    counted = {"tables": counts or COUNTS, "facts": {}}
    document = ({"schema": "foundation-platform.identity-ledger-export.v1", "tables": counts or COUNTS} if first_form
                else {"schema": "foundation-platform.ledger-dump-export.v1", "ledger": "identity-ledger", "counted": counted})
    return {f"{prefix}{NAME}.counts.json": json.dumps(document).encode(), f"{prefix}{NAME}.dump": dump}


class TheFetch(unittest.TestCase):
    def fetch(self, objects, name=NAME, digest=None):
        store, vendor = Store(objects), Vendor()
        seen = []

        def store_factory(credentials):
            seen.append(credentials["writer"])
            return store

        with tempfile.TemporaryDirectory() as into:
            dump = objects.get(f"{collect_lane.LEDGER_EXPORTS}{NAME}.dump", b"")
            digest = digest or hashlib.sha256(dump).hexdigest()
            counts = ledger_dump.fetch("identity-ledger", name, digest, into, vendor, "run-1", store_factory=store_factory)
            files = {path.name: path.read_bytes() for path in pathlib.Path(into).iterdir()}
        return counts, files, store, vendor, seen

    def test_the_export_lands_in_the_volume_with_its_counts_through_the_ledger_import_s_reader(self):
        counts, files, store, vendor, seen = self.fetch(export())
        self.assertEqual(counts, COUNTS)
        self.assertEqual(json.loads(files["counts.json"]), COUNTS)
        self.assertEqual(files["identity-ledger.dump"], DUMP)
        self.assertEqual(json.loads(files["facts.json"]), {})
        self.assertEqual(vendor.calls, [f"{collect_lane.vendor_function(collect_lane.contract())}:{collect_lane.LEDGER_IMPORT}"])
        self.assertEqual(seen, [{"access_key_id": "rk", "secret_access_key": "rs", "session_token": "rt"}])
        # The counts first: the host writes them last, so they mark a whole export.
        self.assertEqual([key for _, key in store.read],
                         [f"{collect_lane.LEDGER_EXPORTS}{NAME}.counts.json", f"{collect_lane.LEDGER_EXPORTS}{NAME}.dump"])

    def test_the_first_form_of_the_identity_export_still_reads(self):
        # The export of 2026-12-09 put the counts at the top (identity-ledger-export.sh, before the contract).
        counts, files, *_ = self.fetch(export(first_form=True))
        self.assertEqual(counts, COUNTS)

    def test_an_export_not_there_yet_fails_and_names_the_host_job(self):
        with self.assertRaises(collect_lane.RunFailed) as raised:
            self.fetch({})
        self.assertIn("bronze_ledger_export", str(raised.exception))

    def test_a_malformed_export_fails(self):
        for counts, dump in (({**COUNTS, "staff": 2}, b"PGDMP"), ({**COUNTS, "staff": 0}, b"PGDMP"),
                             ({k: v for k, v in COUNTS.items() if k != "outbox_event"}, b"PGDMP"),
                             ({**COUNTS, "staff_session": 21}, b"PGDMP"), ({**COUNTS, "staff_role": "1"}, b"PGDMP"),
                             (COUNTS, b"-- plain SQL")):
            with self.subTest(counts=counts, dump=dump), self.assertRaises(collect_lane.RunFailed):
                self.fetch(export(counts, dump))

    def test_a_dump_that_is_not_the_pinned_one_is_never_restored(self):
        # The restore runs the dump as the tables' owner and other host jobs hold the key that writes the exports'
        # prefix: only the bytes the window's change pinned pass.
        planted = b"PGDMP\x01\x0e" + b"GRANT"
        with tempfile.TemporaryDirectory() as into:
            with self.assertRaises(collect_lane.RunFailed) as raised:
                ledger_dump.fetch("identity-ledger", NAME, DIGEST, into, Vendor(), "run-1",
                                  store_factory=lambda credentials: Store(export(dump=planted)))
            self.assertEqual(list(pathlib.Path(into).iterdir()), [])
        self.assertIn(DIGEST, str(raised.exception))

    def test_a_name_or_digest_that_is_not_an_export_s_asks_nothing(self):
        for name, digest in (("unset", DIGEST), ("2026-12-09-industrial-complex", DIGEST),
                             ("../2026-12-09-identity-ledger", DIGEST), (f"{NAME}.dump", DIGEST), (NAME, "unset"),
                             (NAME, DIGEST.upper()), (NAME, DIGEST[:63]), ("2026-12-09-audit-ledger", DIGEST)):
            with self.subTest(name=name, digest=digest), self.assertRaises(collect_lane.RunFailed):
                ledger_dump.fetch("identity-ledger", name, digest, ".", None, "run-1", store_factory=None)
        with self.assertRaises(collect_lane.RunFailed):
            ledger_dump.fetch("staff-ledger", "2026-12-09-staff-ledger", DIGEST, ".", None, "run-1", store_factory=None)


class OneListOfTables(unittest.TestCase):
    def test_the_host_the_fetch_and_the_restore_name_the_same_tables_and_leave_the_old_tokens(self):
        sql = RESTORE_SQL.read_text(encoding="utf-8")
        restore = tuple(re.findall(r"'([a-z_]+)'", re.search(r"ARRAY\[([^\]]*)\]", sql).group(1)))
        self.assertEqual(restore, TABLES)
        # Every table the restore checks empty is one it restores.
        self.assertEqual(tuple(re.findall(r"NOT EXISTS \(SELECT 1 FROM identity\.([a-z_]+)\)", sql)), TABLES)
        created = set(re.findall(r"CREATE TABLE identity\.([a-z_]+)", "".join(
            path.read_text(encoding="utf-8") for path in MIGRATIONS.glob("*.sql"))))
        self.assertLessEqual(set(TABLES), created)
        # Sessions and revoked token ids name the old Zitadel's tokens: they stay behind.
        for old in ("staff_session", "revoked_jti"):
            self.assertNotIn(old, TABLES)
            self.assertIn(old, ledger_dump.ledgers()["identity-ledger"]["left_behind"])

    def test_the_host_dumps_every_ledger_of_the_contract_and_only_in_its_window(self):
        script = EXPORT_SCRIPT.read_text(encoding="utf-8")
        self.assertIn('if [[ "${spec[1]}" != "true" ]]; then', script)
        self.assertLess(script.index('!= "true"'), script.index('--data-only --format=custom "$@"'))
        caller = BRONZE_EXPORT.read_text(encoding="utf-8")
        self.assertIn('config/ledger-dumps.contract.json"); do', caller)
        self.assertIn('ledger-dump-export.sh" "${ledger}"', caller)
        steps = json.loads((PLATFORM / "config" / "deploy-steps.contract.json").read_text(encoding="utf-8"))
        inputs = steps["steps"]["start-once.bronze_ledger_export"]["inputs"] if "steps" in steps else None
        if inputs is not None:
            self.assertLessEqual({"scripts/ops/ledger-dump-export.sh", "config/ledger-dumps.contract.json"}, set(inputs))

    def test_the_host_writes_create_only_and_the_counts_last(self):
        script = EXPORT_SCRIPT.read_text(encoding="utf-8")
        puts = re.findall(r"put-object .*?--key \"\$\{prefix\}\$\{name\}(\.[a-z.]+)\"(.*?)--body", script, re.DOTALL)
        self.assertEqual([suffix for suffix, _ in puts], [".dump", ".counts.json"])
        for _, options in puts:
            self.assertIn("--if-none-match '*'", options)
        self.assertIn("--data-only --format=custom", script)
        image = re.search(r'^LEDGER_AWS_IMAGE="([^"@]+)@([^"]+)"$', script, re.MULTILINE)
        versions = json.loads((PLATFORM.parent.parent / "tools" / "technology-versions.contract.json").read_text(encoding="utf-8"))
        self.assertEqual(versions["container_images"][image.group(1)], image.group(2))


class TheRestoreOnAws(unittest.TestCase):
    def test_it_runs_once_the_window_pins_an_export_and_then_rechecks_after_each_configuration_run(self):
        # The window (2026-12-10) pinned the host's export by its name and its dump's sha256; null leaves nothing to run.
        self.assertRegex(body("local.identity_ledger_export"), r"^\d{4}-\d{2}-\d{2}-identity-ledger$")
        self.assertRegex(body("local.identity_ledger_sha256"), r"^[0-9a-f]{64}$")
        run = body("terraform_data.identity_ledger")
        self.assertEqual(run["lifecycle"][0]["enabled"], "${local.identity_runs && local.identity_ledger_export != null && "
                                                        "local.identity_ledger_sha256 != null}")
        # Once more for the pinned correction (2026-12-10), never per configuration run: the service's rows grow.
        self.assertEqual(body("local.identity_ledger_correction"), "2026-12-10-owner-subject")
        self.assertEqual(run["triggers_replace"], {"export": "${local.identity_ledger_export}",
                                                   "sha256": "${local.identity_ledger_sha256}",
                                                   "correction": "${local.identity_ledger_correction}"})
        self.assertIn('"fetch", "identity-ledger", coalesce(local.identity_ledger_export, "unset"), coalesce(local.identity_ledger_sha256, "unset")',
                      body("aws_ecs_task_definition.identity_ledger")["container_definitions"])
        for address in ("aws_ecs_task_definition.identity_ledger", "aws_iam_role.identity_ledger"):
            self.assertIn("local.identity_runs", references(body(address)), address)

    def test_it_runs_after_the_migrations_and_the_configuration_that_holds_the_owner(self):
        depends = body("terraform_data.identity_ledger")["depends_on"]
        for step in ("${terraform_data.identity_migrate}", "${terraform_data.identity_config}"):
            self.assertIn(step, depends)

    def test_its_role_reads_the_exports_alone_and_the_restore_runs_as_the_migrator(self):
        self.assertEqual(statements("data.aws_iam_policy_document.ledger_dump_fetch"), {"AskTheVendorForTheExports": {
            "sid": "AskTheVendorForTheExports", "actions": ["lambda:InvokeFunction"],
            "resources": ["${aws_lambda_alias.ledger_import.arn}"]}})
        self.assertEqual(body("local.identity_execution_secrets")["ledger"],
                         ["${aws_secretsmanager_secret.identity_database.arn}", "${aws_secretsmanager_secret.identity_results.arn}"])
        definitions = body("aws_ecs_task_definition.identity_ledger")["container_definitions"]
        self.assertIn('{ name = "PGUSER", value = local.identity.database.migrator }', definitions)
        self.assertIn('identity_database.arn}:migrator::', definitions)
        self.assertIn('identity_results.arn}:owner_subject::', definitions)
        self.assertIn('{ containerName = "fetch", condition = "SUCCESS" }', definitions)
        self.assertIn("--single-transaction --set ON_ERROR_STOP=1", definitions)
        self.assertIn('"orchestration/dagster/aws/ledger_dump.py", "fetch", "identity-ledger"', definitions)

    def test_the_restore_refuses_results_that_name_no_owner(self):
        # one() of no users is null: the staff member would be linked to an empty subject and the link check pass.
        restore = (PLATFORM / "infra" / "aws" / "identity-ledger-restore.sql").read_text(encoding="utf-8")
        refusal = restore.index("name no owner subject")
        self.assertLess(refusal, restore.index("\\i /move/restore.sql"))
        self.assertIn("!~ '^[0-9]{6,32}$'", restore[:refusal])
        # The subject classes are logged before the refusal, counts only.
        self.assertLess(restore.index("staff subjects empty=% null=% nil=%"), refusal)
        # The check branch corrects a link to no user (the 01:05Z restore's `<nil>`) and nothing else.
        check = restore[restore.index("\\else"):restore.index("\\endif")]
        self.assertIn("AND previous.zitadel_subject !~ '^[0-9]{6,32}$'", check)
        self.assertIn("version = staff.version + 1", check)
        # ... and appends the change in the same statement, the previous subject by class only.
        self.assertIn("INSERT INTO identity.outbox_event (event_id, type, payload, occurred_at)", check)
        self.assertEqual(check.count("'identity.staff.subject_relinked.v1'"), 2)
        self.assertNotIn("'previous_subject', ", check)
        # The check counts the export's outbox rows, not the correction's.
        self.assertIn("WHERE type <> ''identity.staff.subject_relinked.v1''", restore)

    def test_the_configuration_stores_no_results_without_the_owner_s_user_id(self):
        store = (PLATFORM / "infra" / "aws" / "identity-config.tf").read_text(encoding="utf-8")
        guard = store.index(r"""grep -Eq '\"owner_subject\": *\"[0-9]{6,32}\"' /results/results.json || {""")
        self.assertEqual(store.count("put-secret-value --region"), 2)
        self.assertLess(guard, store.index("put-secret-value --region"))

    def test_the_configuration_names_the_owner_it_re_links_to(self):
        zitadel = aws_stack.stack(PLATFORM / "infra" / "identity-zitadel")
        owner = zitadel["data"]["zitadel_human_users"]["owner"]
        # Either form Zitadel stores the owner's name in, each matched exactly (cmd/setup/03.go), and exactly one in all.
        at_domain = zitadel["data"]["zitadel_human_users"]["owner_at_domain"]
        self.assertEqual(owner["user_name"], "${var.owner_username}")
        self.assertEqual(at_domain["user_name"], "${var.owner_username}@${data.zitadel_org.staff.primary_domain}")
        for lookup in (owner, at_domain):
            self.assertEqual(lookup["user_name_method"], "TEXT_QUERY_METHOD_EQUALS")
        self.assertEqual(zitadel["data"]["zitadel_org"]["staff"]["id"], "${local.org_id}")
        exactly_one = "${length(local.owner_ids) == 1}"
        self.assertEqual(zitadel["output"]["results"]["precondition"][0]["condition"], exactly_one)
        grant = zitadel["resource"]["zitadel_user_grant"]["access_owner"]
        self.assertEqual(grant["lifecycle"][0]["precondition"][0]["condition"], exactly_one)
        results = zitadel["output"]["results"]["value"]
        self.assertIn("owner_subject = one(local.owner_ids)", results)
        self.assertIn({"name": "TF_VAR_owner_username", "value": "${local.zitadel.owner_username}"},
                      body("local.identity_config_inputs"))


if __name__ == "__main__":
    unittest.main()
