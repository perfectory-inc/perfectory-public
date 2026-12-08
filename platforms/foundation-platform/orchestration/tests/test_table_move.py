"""A catalog table whose writer moved to AWS is written in one place at a time (root ADR-0635; coordinator
2026-12-03; its 2026-12-04 addendum, W130).

The run that writes such a table moves to AWS and the table's rows go there once (the publisher's
table_move.rs, inside the Bronze ledger's move). Dawneer stays on the host, where those tables are read-only for
foundation-api (infra/compose/moved-tables-read-only-here.sql), so a row cannot be written where the AWS run no
longer reads it. The class this closes: one table written in two ledgers that are not connected. These tests keep
the places that say which tables move in step, keep the read-only grant on the host, and keep it off the AWS
ledger, where foundation_api is the role the runs and the import write as.
"""

from __future__ import annotations

import json
import pathlib
import re
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
READ_ONLY = PLATFORM / "infra/compose/moved-tables-read-only-here.sql"
GRANTS = PLATFORM / "infra/compose/grant-foundation-runtime.sql"
COMPOSE = PLATFORM / "docker-compose.yml"
MOVES = PLATFORM / "config/table-moves.contract.json"
MODULE = PLATFORM / "services/foundation-outbox-publisher/src/table_move.rs"
IMPORT = PLATFORM / "infra/aws/ledger-import.tf"
AWS = PLATFORM / "infra/aws"
AWS_GRANTS = AWS / "foundation-runtime-grants-aws.sql"


def moved_tables():
    """{group name: [tables whose writer moved]} of config/table-moves.contract.json, which table_move.rs compiles
    in; a group's `copied` tables (rows it references, still written on the host) are not among them."""
    contract = json.loads(MOVES.read_text(encoding="utf-8"))
    return {move["name"]: [table for table, _ in move["tables"] if table not in move.get("copied", [])]
            for move in contract["moves"]}


# The tile tables that stay on the host (W135): the PostGIS-era manifest and artifacts, which nothing writes, and
# the build jobs and refresh observations, a bake's own history (the AWS ledger writes its own from its first bake).
TILE_TABLES_LEFT = {"vector_tile_artifact", "vector_tile_artifact_source_file_asset", "vector_tile_manifest",
                    "vector_tile_build_job", "vector_tile_refresh_observation"}


def migration_tables(pattern):
    """Every catalog table a migration creates whose name matches `pattern`."""
    names = set()
    for migration in (PLATFORM / "migrations").glob("*.sql"):
        names.update(re.findall(rf"CREATE TABLE catalog\.({pattern})\b", migration.read_text(encoding="utf-8")))
    return names


QUALIFIED = r"([a-z_]+\.[a-z_0-9]+)"


def foreign_keys():
    """{(table, constraint): (columns, referenced table)} of the schema the migrations build, in their order: a
    constraint a later migration drops (or whose table it drops) is gone. Column-level REFERENCES take PostgreSQL's
    default name, <table>_<column>_fkey."""
    found = {}
    for path in sorted((PLATFORM / "migrations").glob("*.sql")):
        text = re.sub(r"--[^\n]*", "", path.read_text(encoding="utf-8"))
        for statement in re.split(r";\s*\n", text):
            created = re.match(r"\s*CREATE TABLE (?:IF NOT EXISTS )?" + QUALIFIED + r"\s*\((.*)\)\s*$", statement, re.S)
            if created:
                table = created.group(1)
                for part in re.split(r",\s*\n", created.group(2)):
                    referenced = re.search(r"REFERENCES\s+" + QUALIFIED, part)
                    if not referenced:
                        continue
                    named = re.match(r"\s*CONSTRAINT\s+(\w+)", part)
                    listed = re.search(r"FOREIGN KEY\s*\(([^)]*)\)", part)
                    columns = [column.strip() for column in (listed.group(1) if listed else part.split()[0]).split(",")]
                    name = named.group(1) if named else f"{table.split('.')[1]}_{columns[0]}_fkey"
                    found[(table, name)] = (columns, referenced.group(1))
                continue
            altered = re.match(r"\s*ALTER TABLE (?:IF EXISTS )?(?:ONLY )?" + QUALIFIED + r"\s+(.*)$", statement, re.S)
            if altered:
                table = altered.group(1)
                for name in re.findall(r"DROP CONSTRAINT (?:IF EXISTS )?(\w+)", altered.group(2)):
                    found.pop((table, name), None)
                for name, columns, referenced in re.findall(
                        r"ADD CONSTRAINT (\w+)\s+FOREIGN KEY\s*\(([^)]*)\)\s*REFERENCES\s+" + QUALIFIED, altered.group(2)):
                    found[(table, name)] = ([column.strip() for column in columns.split(",")], referenced)
            dropped = re.match(r"\s*DROP TABLE (?:IF EXISTS )?" + QUALIFIED, statement)
            if dropped:
                for key in [key for key in found if key[0] == dropped.group(1)]:
                    found.pop(key)
    return found


class EveryReferenceIsMovedFirst(unittest.TestCase):
    """The class of 2026-12-09 (apply 48160191237): the tile ledger's import was refused by a foreign key into a table
    no group moved. Every foreign key of a moved table, read from the migrations, points at a table a group writes
    before it (an earlier group, or earlier in its own), at its own table through the group's self_reference, at a row
    the group writes later through its deferred columns, or is declared unused with a reason (the export refuses a row
    that fills it)."""

    def test_every_foreign_key_of_a_moved_table_is_satisfied_by_the_order_or_declared_unused(self):
        moves = json.loads(MOVES.read_text(encoding="utf-8"))["moves"]
        position = {f"catalog.{table}": (index, order, move)
                    for index, move in enumerate(moves) for order, (table, _) in enumerate(move["tables"])}
        problems, declared_used = [], set()
        for (table, name), (columns, referenced) in sorted(foreign_keys().items()):
            if table not in position:
                continue
            index, order, move = position[table]
            short = table.split(".", 1)[1]
            unused = [entry for entry in move.get("unused_references", {}).get(short, [])
                      if entry["references"] == referenced and set(entry["columns"]) <= set(columns)]
            if unused:
                declared_used.add((short, referenced))
                continue
            self_reference = move.get("self_reference") or {}
            deferred = move.get("deferred") or {}
            if referenced == table and self_reference.get("table") == short and self_reference.get("column") in columns:
                continue
            if deferred.get("table") == short and set(deferred["columns"]) & set(columns) and referenced in position \
                    and position[referenced][0] == index:
                continue
            if referenced not in position:
                problems.append(f"{name}: {table} references {referenced}, which no group moves")
            elif position[referenced][:2] >= (index, order):
                problems.append(f"{name}: {table} is written before {referenced}, which it references")
        self.assertEqual(problems, [])
        # A declaration names a foreign key that exists.
        for move in moves:
            for short, entries in move.get("unused_references", {}).items():
                for entry in entries:
                    with self.subTest(table=short, references=entry["references"]):
                        self.assertIn((short, entry["references"]), declared_used)
                        self.assertTrue(entry["reason"])

    def test_the_reader_sees_the_constraint_that_refused_the_import(self):
        keys = foreign_keys()
        self.assertEqual(keys[("catalog.vector_tile_release", "vector_tile_release_projection_load_fkey")],
                         (["postgis_projection_revision"], "serving_postgis.spatial_projection_load"))
        # Dropped by a later migration: the release's revision reference moved to the publication revisions.
        self.assertEqual(keys[("catalog.vector_tile_release", "vector_tile_release_data_revision_fkey")][1],
                         "catalog.publication_revision")


class TableMoveTest(unittest.TestCase):
    def test_the_host_grant_takes_the_writes_of_exactly_the_tables_that_move(self):
        revoked = re.search(r"REVOKE INSERT, UPDATE, DELETE, TRUNCATE ON TABLE(.*?)FROM foundation_api;",
                            READ_ONLY.read_text(encoding="utf-8"), re.S)
        self.assertIsNotNone(revoked, "the read-only grant takes no write from foundation_api")
        named = re.findall(r"catalog\.(\w+)", revoked.group(1))
        moved = [table for tables in moved_tables().values() for table in tables]
        self.assertEqual(sorted(named), sorted(moved))

    def test_a_new_table_of_a_moved_group_moves_too(self):
        # A new steward or canonical-complex table moves too, or a row written on it stays behind on the host.
        groups = moved_tables()
        self.assertEqual(set(groups), {"lineage-stewardship", "industrial-complex", "vector-tile-ledger"})
        self.assertEqual(set(groups["lineage-stewardship"]), migration_tables(r"lineage_(?:review|steward)_\w+"))
        self.assertEqual(set(groups["industrial-complex"]),
                         migration_tables(r"industrial_complex(?:_retired_id)?"))
        # A new tile table either moves with the publication ledger or is named as left on the host.
        self.assertEqual(set(groups["vector-tile-ledger"]),
                         (migration_tables(r"vector_tile_\w+") - TILE_TABLES_LEFT) | {"publication_revision"})

    def test_a_group_s_selections_name_its_own_tables_and_declared_sets(self):
        contract = json.loads(MOVES.read_text(encoding="utf-8"))
        for move in contract["moves"]:
            tables = {table for table, _ in move["tables"]}
            self.assertLessEqual(set(move.get("copied", [])) | set(move.get("rows", {})) | set(move.get("exported_as", {}))
                                 | set(move.get("unused_references", {})), tables, move["name"])
            if move.get("deferred"):
                self.assertIn(move["deferred"]["table"], tables)
            if move.get("once"):
                self.assertIn(move["once"], tables)
            for text in [*move.get("rows", {}).values(), *move.get("sets", {}).values(),
                         *move.get("exported_as", {}).values()]:
                self.assertLessEqual(set(re.findall(r"\{(\w+)\}", text)), set(move.get("sets", {})), text)

    def test_the_host_runs_it_after_the_blanket_grant(self):
        compose = COMPOSE.read_text(encoding="utf-8")
        service = compose.split("  foundation-runtime-grants:\n", 1)[1].split("\n\n", 1)[0]
        self.assertIn("./infra/compose/moved-tables-read-only-here.sql:/workspace/moved-tables-read-only-here.sql:ro",
                      service)
        files = re.findall(r'"--file=/workspace/([\w.-]+)"', service)
        self.assertEqual(files, ["grant-foundation-runtime.sql", "moved-tables-read-only-here.sql"])

    def test_the_module_compiles_the_contract_in_and_the_import_follows_it(self):
        # The gap of 2026-12-04: the import ran only when the ledger sources or the importer changed, so a group
        # exported after the apply that added it would never have been imported.
        self.assertIn('include_str!("../../../config/table-moves.contract.json")', MODULE.read_text(encoding="utf-8"))
        self.assertIn('filesha256("${path.module}/../../config/table-moves.contract.json")', IMPORT.read_text(encoding="utf-8"))

    def test_the_aws_ledger_keeps_the_writes(self):
        for path in AWS.rglob("*"):
            if path.is_file() and path.suffix in {".tf", ".sh", ".sql", ".json"}:
                self.assertNotIn("moved-tables-read-only-here", path.read_text(encoding="utf-8"), path)
        grants = GRANTS.read_text(encoding="utf-8")
        # A table the shared file narrows for its own reason (the revision ledgers) gets the write on AWS, to the
        # publisher role alone, which the ledger import connects as.
        given_back = set(re.findall(r"GRANT INSERT ON TABLE catalog\.(\w+) TO foundation_publisher;",
                                    AWS_GRANTS.read_text(encoding="utf-8")))
        for table in [table for tables in moved_tables().values() for table in tables]:
            if table in given_back:
                continue
            self.assertNotIn(f"catalog.{table}", grants,
                             "the shared grants file runs on the AWS ledger too; the host-only narrowing has its own file")
        self.assertIn('file("${path.module}/foundation-runtime-grants-aws.sql")',
                      (AWS / "foundation-database.tf").read_text(encoding="utf-8"))
        # The runtime role gets nothing back: foundation-api connects as it once the staff plane moves.
        self.assertNotIn("TO foundation_api", AWS_GRANTS.read_text(encoding="utf-8"))
        self.assertIn("aws_secretsmanager_secret.foundation_publisher.arn", IMPORT.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
