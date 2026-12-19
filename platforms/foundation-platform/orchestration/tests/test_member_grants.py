"""Only the member service's role reaches the schema member, and it reaches nothing else but the broker roster (root
ADR-0664 §4).

What failing this prevents (root ADR-0001): a lane run, the staff console or the listing service reading a person's
name, e-mail or phone because a grant file or a migration gave its role a right on the member schema; or the member
service's role reaching data beyond the roster it joins.
"""

import pathlib
import re
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
GRANT_FILES = [PLATFORM / "infra" / "compose" / "grant-foundation-runtime.sql",
               PLATFORM / "infra" / "aws" / "foundation-runtime-grants-aws.sql",
               *sorted((PLATFORM / "migrations").glob("*.sql"))]
MEMBER_ROLE = "foundation_member"
# What the member role holds outside the schema member: the roster's two tables (config/member.contract.json x-member.roster)
# and the audit chain's door for its read audit (ADR-0664 §5).
OUTSIDE = {"SCHEMA catalog", "TABLE catalog.real_estate_broker_office, catalog.real_estate_broker_member", "SCHEMA audit",
           "FUNCTION audit.append(uuid, timestamptz, text, text, text, text, text, uuid, text, text, boolean, text, text, "
           "text, jsonb, jsonb, text, text, text, text, text, uuid)"}

GRANT = re.compile(r"\b(GRANT|ALTER\s+DEFAULT\s+PRIVILEGES)\b(.*?);", re.IGNORECASE | re.DOTALL)


def statements():
    """Every GRANT and ALTER DEFAULT PRIVILEGES statement of the grant files and migrations, comments left out."""
    for path in GRANT_FILES:
        text = re.sub(r"--[^\n]*", "", path.read_text(encoding="utf-8"))
        for match in GRANT.finditer(text):
            yield path.name, " ".join(match.group(0).split())


def grantees(statement):
    return {role.strip().lower() for role in re.split(r"\bTO\b", statement, flags=re.IGNORECASE)[-1].rstrip(";").split(",")}


def on_member(statement):
    return re.search(r"\b(SCHEMA\s+member\b|member\.)", statement, re.IGNORECASE) is not None


class TheMemberSchemaIsTheMemberRolesAlone(unittest.TestCase):
    def test_no_other_role_is_granted_anything_on_it(self):
        for name, statement in statements():
            if on_member(statement):
                self.assertEqual(grantees(statement), {MEMBER_ROLE}, f"{name}: {statement}")

    def test_on_it_the_member_role_adds_and_never_rewrites(self):
        for name, statement in statements():
            if on_member(statement):
                self.assertRegex(statement, r"^GRANT (USAGE|SELECT|INSERT) ON ", f"{name}: {statement}")

    def test_the_member_role_is_granted_on_it(self):
        self.assertTrue(any(on_member(statement) and grantees(statement) == {MEMBER_ROLE}
                            for _name, statement in statements()))

    def test_outside_it_the_member_role_reads_the_roster_alone(self):
        outside = set()
        for _name, statement in statements():
            if MEMBER_ROLE in grantees(statement) and not on_member(statement):
                self.assertRegex(statement, r"^GRANT (USAGE|SELECT|EXECUTE) ON ", statement)
                outside.add(re.search(r" ON (.*?) TO ", statement).group(1))
        self.assertEqual(outside, OUTSIDE)


if __name__ == "__main__":
    unittest.main()
