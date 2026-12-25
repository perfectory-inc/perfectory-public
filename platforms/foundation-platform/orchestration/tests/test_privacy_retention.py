"""The retention list is the one place a kind of personal data gets its period (config/privacy-retention.contract.json).

A member or listing table nobody classified is personal data with no period and no erasure; a backup period the policy
sentence does not match promises a member less than the backups keep; a store kept for a period with no code that ends
it keeps the data forever. These tests refuse all three.
"""

import json
import pathlib
import re
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
CONTRACT = PLATFORM / "config/privacy-retention.contract.json"
PLATFORM_CONTRACT = PLATFORM / "config/aws-platform.contract.json"
MIGRATIONS = sorted((PLATFORM / "migrations").glob("*.sql"))
MEMBER_ERASURE = PLATFORM / "services/foundation-member-api/src/erasure.rs"
LISTING_ERASURE = PLATFORM / "services/foundation-listing-api/src/erase.rs"
PRIVACY_RUN = PLATFORM / "orchestration/foundation_dagster/privacy.py"
GONGZZANG_STACK = PLATFORM / "infra/aws/gongzzang.tf"
INQUIRY_STACK = PLATFORM / "infra/aws/inquiries.tf"
# The first privacy policy draft the console imports and the revisions a release adds to it (staff revise it there; the
# store is the wording's one source).
PRIVACY_POLICY_DRAFT = [PLATFORM / "migrations/20261223090000_terms_versions_are_drafted_and_approved_in_the_console.sql",
                        PLATFORM / "migrations/20261226160000_a_closed_listings_papers_go_and_the_privacy_policy_says_when.sql",
                        PLATFORM / "migrations/20261226170000_a_decided_claims_agent_papers_go_and_the_privacy_policy_says_when.sql",
                        PLATFORM / "migrations/20261227093100_the_privacy_policy_keeps_the_access_record_two_years.sql"]


def text(path):
    return path.read_text(encoding="utf-8")


def member_expiries():
    """The kinds the member API's erase ends (erasure.rs EXPIRIES)."""
    block = re.search(r"pub const EXPIRIES: \[\(&str, &str\); \d+\] = \[(.*?)\n\];", text(MEMBER_ERASURE), re.S)
    return set(re.findall(r'^\s*\(\s*"([a-z_]+)",', block.group(1), re.M)) if block else set()


def listing_expiry():
    """The kind the listing API's erase-owner ends (erase.rs EXPIRES)."""
    found = re.search(r'pub const EXPIRES: &str = "([a-z_]+)";', text(LISTING_ERASURE))
    return found.group(1) if found else None


def report_expiry():
    """The kind the listing API's erase-owner ends for reports (erase.rs REPORTS_EXPIRE)."""
    found = re.search(r'pub const REPORTS_EXPIRE: &str = "([a-z_]+)";', text(LISTING_ERASURE))
    return found.group(1) if found else None


def report_function_deletes(table):
    """Whether the migration's listing_reports_past_retention deletes from `table`."""
    return any("listing.listing_reports_past_retention" in text(path) and f"DELETE FROM {table} " in text(path)
               for path in MIGRATIONS)


def listing_function_deletes(table):
    """Whether the migration's listings_past_retention deletes from `table`."""
    return any("listing.listings_past_retention" in text(path) and f"DELETE FROM {table}" in text(path)
               for path in MIGRATIONS)


def goes_with(table, parent):
    """Whether a migration makes `table` with a key into `parent` whose delete takes its rows along."""
    made = rf"CREATE TABLE {re.escape(table)} \((?:(?!\n\);).)*REFERENCES {re.escape(parent)} \([a-z_, ]+\) ON DELETE CASCADE"
    return any(re.search(made, text(path), re.S) for path in MIGRATIONS)


def expiry_of(store, kind, platform):
    """Why `store` of kept kind `kind` ends after its days, or None when no code ends it."""
    name = kind["kind"]
    if store.startswith("member."):
        return "member API erase EXPIRIES" if name in member_expiries() else None
    if store in ("listing.listing", "listing.listing_version", "listing.outbox_event"):
        return ("listing.listings_past_retention via erase-owner"
                if listing_expiry() == name and listing_function_deletes(store) else None)
    if store == "listing.entrustment":
        return ("listing.listings_past_retention with its version"
                if listing_expiry() == name and goes_with(store, "listing.listing_version") else None)
    if store in ("listing.validity_answer", "listing.validity_notice"):
        return ("listing.listings_past_retention with its listing"
                if listing_expiry() == name and goes_with(store, "listing.listing") else None)
    if store in ("listing.listing_report", "listing.listing_report_decision"):
        return ("listing.listing_reports_past_retention via erase-owner"
                if report_expiry() == name and report_function_deletes(store) else None)
    if store == "listing.listing_report_undone":
        return ("listing.listing_reports_past_retention with its decision"
                if report_expiry() == name and goes_with(store, "listing.listing_report_decision") else None)
    if store == "media.listing_photo":
        run = text(PRIVACY_RUN)
        return ("the erasure run's photo delete"
                if listing_expiry() == name and "listing_photos(" in run and "delete_photos(" in run else None)
    if store.startswith("gongzzang."):
        return "gongzzang stack keep days" if f'contains(kind.stores, "{store}")' in text(GONGZZANG_STACK) else None
    if store == "s3.inquiry_mail":
        inquiries = text(INQUIRY_STACK)
        return ("the inquiry bucket's lifecycle"
                if f'contains(kind.stores, "{store}")' in inquiries and "days = local.inquiry_days" in inquiries else None)
    if store == "cloudwatch.logs":
        return "ECS log retention" if platform["logs"]["retention_days"] == kind["days"] else None
    return None


def load(path):
    return json.loads(path.read_text(encoding="utf-8"))


def at(document, dotted):
    for part in dotted.split("."):
        document = document[part]
    return document


def created_tables():
    pattern = re.compile(r"CREATE\s+TABLE\s+(?:IF\s+NOT\s+EXISTS\s+)?((?:member|listing)\.[a-z_]+)", re.IGNORECASE)
    dropped = re.compile(r"^DROP\s+TABLE\s+([^;]+);", re.IGNORECASE | re.MULTILINE)
    tables = set()
    for path in sorted(MIGRATIONS):
        text = path.read_text(encoding="utf-8")
        tables |= {match.lower() for match in pattern.findall(text)}
        tables -= {name for names in dropped.findall(text) for name in re.findall(r"(?:member|listing)\.[a-z_]+", names)}
    return tables


class RetentionContract(unittest.TestCase):
    def setUp(self):
        self.contract = load(CONTRACT)
        self.platform = load(PLATFORM_CONTRACT)

    def test_every_member_and_listing_table_is_classified(self):
        stores = [store for kind in self.contract["kinds"] for store in kind["stores"]]
        self.assertEqual(len(stores), len(set(stores)), "a store belongs to one kind")
        classified = set(stores) | set(self.contract["not_personal"])
        tables = created_tables()
        self.assertIn("member.contact_version", tables)
        self.assertEqual(tables - classified, set(), "a member or listing table with no retention kind")

    def test_each_kind_says_what_leaving_does(self):
        # Every kind a leaving erases waits the one period; none states days of its own.
        self.assertIsInstance(self.contract["after_leave_days"], int)
        self.assertGreater(self.contract["after_leave_days"], 0)
        for kind in self.contract["kinds"]:
            with self.subTest(kind=kind["kind"]):
                self.assertIn(kind["on_leave"], {"erase", "keep", "id_only"})
                self.assertTrue(kind["basis"].strip())
                if kind["on_leave"] == "keep":
                    self.assertIsInstance(kind["days"], int)
                    self.assertGreater(kind["days"], 0)
                else:
                    self.assertIsNone(kind["days"])
                if "days_after_close" in kind:
                    self.assertIsInstance(kind["days_after_close"], int)
                    self.assertGreater(kind["days_after_close"], 0)

    def test_what_waits_for_no_days_is_a_document_type_the_member_api_takes(self):
        api = json.loads(text(PLATFORM / "generated" / "openapi" / "member.v1.json"))
        kinds = api["components"]["schemas"]["DocumentKind"]["enum"]
        [papers] = [kind["at_once"] for kind in self.contract["kinds"] if "at_once" in kind]
        for paper in papers:
            self.assertIn(paper, kinds)

    def test_every_kept_store_has_the_code_that_ends_it(self):
        for kind in self.contract["kinds"]:
            if kind["on_leave"] != "keep" and "days_after_close" not in kind:
                continue
            for store in kind["stores"]:
                with self.subTest(kind=kind["kind"], store=store):
                    self.assertIsNotNone(expiry_of(store, kind, self.platform),
                                         f"{store} is kept {kind['days']} days and nothing ends it")

    def test_the_erasure_ledger_outlives_every_backup(self):
        # A restore brings a member back; only the ledger says to erase them again. No rule may expire it.
        self.assertIsNone(self.contract["ledger"]["days"])
        for path in (PLATFORM / "infra").glob("*/*.tf"):
            for block in re.findall(r'"aws_s3_bucket_lifecycle_configuration" "\w+" \{(.*?)\n\}', text(path), re.S):
                self.assertNotIn("aws_s3_bucket.audit.", block, path.name)
                self.assertNotIn("audit.bucket", block, path.name)

    def test_the_backup_sentence_matches_the_backups_the_stack_keeps(self):
        backup = self.contract["backup"]
        pitr = at(self.platform, backup["pitr_days_from"])
        monthly = at(self.platform, backup["monthly_days_from"])

        def spoken(days):
            return f"{days // 365}년" if days % 365 == 0 else f"{days}일"

        self.assertIn(f"매일 백업은 최대 {spoken(pitr)}", backup["notice"])
        self.assertIn(f"매월 1일 백업은 최대 {spoken(monthly)}", backup["notice"])
        self.assertIn(f"백업에 남은 연락처도 최대 {spoken(at(self.platform, backup['contact_key_days_from']))} 뒤에는",
                      backup["notice"])

    def test_the_privacy_policy_states_each_kinds_period_and_the_backup_sentence(self):
        """Each kind's row in the draft (marked <!-- kind -->) says this list's period; the backup sentence is verbatim.
        The draft's rows of the kinds a leaving erases still say 지체 없이, not after_leave_days: the rewritten policy
        states it, and this test then reads it."""
        policy = ""
        for path in PRIVACY_POLICY_DRAFT:
            sql = text(path)
            for old, new in re.findall(r"replace\(body ->> 'body', '([^']+)', '([^']+)'\)", sql):
                self.assertIn(old, policy, path.name)
                policy = policy.replace(old, new)
            policy += "\n" + sql

        def period(days):
            if days % 365 == 0:
                return f"{days // 365}년"
            return f"{round(days / 30.5)}개월" if days > 31 else f"{days}일"

        for kind in self.contract["kinds"]:
            rows = [line for line in policy.splitlines() if f"<!-- {kind['kind']} -->" in line]
            self.assertEqual(len(rows), 1, f"the privacy policy marks {kind['kind']} once")
            if kind["on_leave"] == "keep":
                self.assertIn(period(kind["days"]), rows[0], kind["kind"])
            if "days_after_close" in kind:
                self.assertIn(period(kind["days_after_close"]), rows[0], kind["kind"])
        self.assertIn(self.contract["backup"]["notice"], policy)

    def test_an_unreviewed_period_says_so_where_a_member_reads_it(self):
        if self.contract["legal_review"] != "done":
            self.assertIn("법무 확인 전", self.contract["backup"]["notice"])


if __name__ == "__main__":
    unittest.main()
