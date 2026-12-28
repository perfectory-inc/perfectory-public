"""One question of production, asked before the sale documents are baked and deleted with this file: which file does each
paper checked by the newest rules show? A file cut of a paper is named by its own hash, which no other machine's cut of
the same pages need have, so the files are looked at under the names their check recorded. The run's log holds counts and
hashes."""

import json

from foundation_dagster.door_comparison import answered

NAME = "shown_files"
TABLE = "silver.media_paper_check"
# The table whose run asks it: a table has one question, and TABLE has another's (personal_number_count.py).
ASKED_WITH = "silver.onbid_announcement_detail"
# How many papers a line of the log names.
LINE = 25
QUESTION = f"""WITH checked AS (SELECT * FROM {{source}} WHERE checker_version = (
    SELECT arg_max(checker_version, checked_at_utc) FROM {{source}})),
numbered AS (SELECT *, row_number() OVER (ORDER BY sha256, shown_sha256) - 1 AS nth FROM checked WHERE outcome = 'shown')
SELECT checker_version, outcome, count(*) AS papers, count(DISTINCT sha256) AS distinct_papers,
  count(DISTINCT shown_sha256) AS files, NULL AS line, NULL AS names FROM checked GROUP BY ALL
UNION ALL SELECT checker_version, outcome, count(*), count(DISTINCT sha256), count(DISTINCT shown_sha256), nth // {LINE} AS line,
  string_agg(sha256 || ' ' || coalesce(shown_sha256, '-') || ' ' || media_format, ', ' ORDER BY nth) FROM numbered GROUP BY ALL
ORDER BY line NULLS FIRST, outcome"""


def ask(read, log):
    """A line for each outcome, then the shown papers, each with its file and its format, a few a line."""
    for row in answered(read, NAME, TABLE, QUESTION):
        log(f"{NAME}: " + json.dumps(row, ensure_ascii=False))
