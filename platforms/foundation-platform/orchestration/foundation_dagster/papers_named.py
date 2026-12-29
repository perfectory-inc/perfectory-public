"""One question of production, asked before the auction documents are baked and deleted with this file: how many of them
name a paper's file? A file is named by its hash, so every hash a document holds is a paper's but those of its pictures:
one that stands where nobody thought of is counted too. The log holds counts, never a file's name."""

import json

from foundation_dagster.door_comparison import answered
from foundation_dagster.personal_number_count import DOCUMENTS

NAME = "papers_named"
# The table a run names to ask this: a table has one question, and that of the checked papers has another's
# (personal_number_count.py).
ASKED_WITH = "silver.court_auction_appraisal"
HASH = "[0-9a-f]{64}"
# Where a document names a picture. A source also lists an appraisal there, and a paper that came as one.
PICTURES = ("cases[*].photos[*]", "items[*].photos[*]", "items[*].photos[*].original", "items[*].media[*]")
FORMATS = ("jpg", "png", "gif", "webp", "avif", "bmp")
PAPER_KINDS = ("appraisal", "announcement_attachment")


def question(column):
    """One row: the current documents, those that name a paper's file, and the files of papers and of pictures they
    name. Pictures there are: a count of none would say the documents were not read."""
    pictures = ", ".join(f"json_extract({column}, '$.{path}')" for path in PICTURES)
    return f"""WITH named AS MATERIALIZED (SELECT pnu, version_seq, row_state,
    len(regexp_extract_all({column}, '{HASH}')) AS files, len(list_filter(flatten([{pictures}]), lambda picture:
      regexp_full_match(picture ->> '$.sha256', '{HASH}') AND (picture ->> '$.media_format') IN {FORMATS}
      AND coalesce(picture ->> '$.media_kind', '') NOT IN {PAPER_KINDS})) AS pictures FROM {{source}}),
newest AS (SELECT * FROM named QUALIFY rank() OVER (PARTITION BY pnu ORDER BY version_seq DESC) = 1)
SELECT count(*) AS documents, count_if(files > pictures) AS held, CAST(sum(files - pictures) AS BIGINT) AS papers,
  CAST(sum(pictures) AS BIGINT) AS pictures FROM newest WHERE row_state IS DISTINCT FROM 'removed'"""


def ask(read, log):
    for table, column in DOCUMENTS.items():
        for row in answered(read, NAME, table, question(column)):
            log(f"{NAME}: " + json.dumps({"table": table, **row}))
