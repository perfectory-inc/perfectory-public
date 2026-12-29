"""The one question of the papers' files in the auction documents (orchestration/foundation_dagster/papers_named.py;
deleted with it). Its hashes are synthetic."""

import json
import unittest

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import contract_check, papers_named


def file(number, media_format="pdf", **more):
    """A file of a document: named by its hash, or by none when `number` is None."""
    return {"media_format": media_format, "sha256": number if number is None else f"{number:064x}", **more}


COURT, PUBLIC = papers_named.DOCUMENTS
PICTURE = file(1, "jpg", media_kind="photo")
# A document of each table without a paper's file: its papers are said by name alone, its pictures stay.
CLOSED = {
    COURT: {"cases": [{"appraisal": {"report": None}, "photos": [PICTURE]}, {"appraisal": None, "photos": []}]},
    PUBLIC: {"items": [{"detail": {"apsl_evl_clg_list": [file(None)]}, "media": [file(2, "png", media_kind="location_map")],
                        "photos": [{**PICTURE, "original": file(3, "jpg")}, {**PICTURE, "original": None}]},
                       {"detail": None, "media": [], "photos": []}],
             "announcements": [{"atch_file_list": [file(None, "hwp", paper_kind="notice")]}]}}
# The same with one paper's file, at each place that may name one and at one nobody thought of.
OPEN = {
    COURT: [{"cases": [{"appraisal": {"report": file(9)}, "photos": [PICTURE]}]},
            {"cases": [{"appraisal": None, "photos": [PICTURE, file(9, media_kind="photo")]}]},
            {"cases": [{"appraisal": None, "photos": [PICTURE], "elsewhere": [f"/files/{9:064x}.pdf"]}]}],
    PUBLIC: [{"items": [{"detail": {"apsl_evl_clg_list": [file(9)]}, "photos": [PICTURE]}]},
             {"items": [{"detail": None, "photos": [PICTURE, file(9, "jpg", media_kind="appraisal")]}]},
             {"items": [{"detail": None, "photos": [PICTURE], "media": [file(9, media_kind="location_map")]}]},
             {"items": [{"photos": [PICTURE]}], "announcements": [{"atch_file_list": [file(9, "jpg", paper_kind="notice")]}]}]}


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class TheFilesOfPapersAreCounted(unittest.TestCase):
    def asked(self, documents):
        """What the log holds of the tables, whose rows are `documents`: (number, version, state, document) each."""
        engine, lines = duckdb.connect(), []
        for table, rows in documents.items():
            engine.execute(f'CREATE TABLE "{table}" (pnu VARCHAR, version_seq BIGINT, row_state VARCHAR, '
                           f"{papers_named.DOCUMENTS[table]} VARCHAR)")
            engine.executemany(f'INSERT INTO "{table}" VALUES (?, ?, ?, ?)',
                               [(*row, json.dumps(document, separators=(",", ":"))) for *row, document in rows])

        def read(queries):
            [(table, sql, _)] = queries
            found = engine.execute(sql.replace("{source}", f'"{table}"'))
            names = [column[0] for column in found.description]
            return [{"table": table, "rows": [dict(zip(names, row, strict=True)) for row in found.fetchall()]}]

        contract_check.ONCE[papers_named.ASKED_WITH](read, log=lines.append)
        self.assertNotIn("0" * 63, "\n".join(lines))
        return {row.pop("table"): row for row in (json.loads(line.removeprefix("papers_named: ")) for line in lines)}

    def test_a_document_whose_papers_are_names_alone_holds_none(self):
        # An older version and a removed document name one: neither is current.
        found = self.asked({table: [("1", 2, None, closed), ("1", 1, None, OPEN[table][0]), ("2", 1, "removed", OPEN[table][0])]
                            for table, closed in CLOSED.items()})
        self.assertEqual(found, {COURT: {"documents": 1, "held": 0, "papers": 0, "pictures": 1},
                                 PUBLIC: {"documents": 1, "held": 0, "papers": 0, "pictures": 4}})

    def test_a_paper_s_file_is_counted_wherever_it_stands(self):
        found = self.asked({table: [(str(at), 1, None, document) for at, document in enumerate([CLOSED[table], *documents])]
                            for table, documents in OPEN.items()})
        self.assertEqual({table: (row["documents"], row["held"], row["papers"]) for table, row in found.items()},
                         {COURT: (4, 3, 3), PUBLIC: (5, 4, 4)})

    def test_a_lane_writes_each_table(self):
        self.assertLessEqual({papers_named.ASKED_WITH, *papers_named.DOCUMENTS}, set(contract_check.writers()))


if __name__ == "__main__":
    unittest.main()
