"""One question of production, asked before and after the auction documents are built again and deleted with this file:
how many of them hold a person's number? Each form of the rule they are built with
(datasets/functions/personal_numbers_hidden.sql) is looked for alone in the current documents: the tables before must hold
some, or the question finds nothing, and the tables after none. The log holds counts, never a text."""

import json
import re

from foundation_dagster import collect_lane
from foundation_dagster.door_comparison import answered

NAME = "personal_number_count"
FUNCTION = "datasets/functions/personal_numbers_hidden.sql"
# The table a run names to ask this: a small one whose own checks pass before and after. The documents' tables fail
# theirs until they are built again, for the place their contracts key them by is empty.
ASKED_WITH = "silver.media_paper_check"
DOCUMENTS = {"gold.parcel_court_auction": "court_auction_json", "gold.parcel_public_auction": "public_auction_json"}


def forms():
    """The rule's forms, each the SQL literal the function's file writes on a line of its own: a registration number, a
    mobile telephone, a date of birth, a year or day of birth beside a name."""
    written = (collect_lane.PLATFORM_ROOT / FUNCTION).read_text(encoding="utf-8")
    return re.findall(r"^\s*('.*'),?$", written, re.MULTILINE)


def question(column):
    """One row: the current documents, those that hold a form and those that hold each. The texts are read before the
    rows are ranked, so none is sorted."""
    found = forms()
    each = ", ".join(f"count_if(holds[{n}]) AS form_{n}" for n in range(1, len(found) + 1))
    return f"""WITH judged AS MATERIALIZED (SELECT pnu, version_seq, row_state,
    [{', '.join(f'regexp_matches({column}, {form})' for form in found)}] AS holds FROM {{source}}),
newest AS (SELECT * FROM judged QUALIFY rank() OVER (PARTITION BY pnu ORDER BY version_seq DESC) = 1)
SELECT count(*) AS documents, count_if(list_contains(holds, true)) AS held, {each}
FROM newest WHERE row_state IS DISTINCT FROM 'removed'"""


def ask(read, log):
    for table, column in DOCUMENTS.items():
        for row in answered(read, NAME, table, question(column)):
            log(f"{NAME}: " + json.dumps({"table": table, **row}))
