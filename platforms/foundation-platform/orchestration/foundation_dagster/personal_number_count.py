"""One question of production, asked before and after the auction documents are built again and deleted with this file:
how many of them hold a person's number? Each form of the rule they are built with
(datasets/functions/personal_numbers_hidden.sql) is looked for alone in the current documents: the tables before must hold
some, or the question finds nothing, and the tables after none. A digit the rule of the names (person_name.sql) left in
one, or a letter its source masks, is told by what the name looks like. Of the masked names it is asked whether another
field of the document says them whole. The log holds counts and shapes, never a text or a name."""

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
# Where each document says a person's name.
NAMES = {
    "gold.parcel_court_auction": ("cases[*].parties[*].names[*]", "cases[*].survey.tenants[*].name",
                                  "cases[*].appraisal.appraiser_name"),
    "gold.parcel_public_auction": tuple(f"items[*].detail.{name}" for name in (
        "apsl_evl_clg_list[*].apsl_appr_nm", "dtbt_rqr_mtrs_list[*].acpm_prpt_bond_dcl_flnm",
        "leas_inf_list[*].cltr_inpr_nm", "ocpy_rel_list[*].acpm_prpt_ocpy_irps_flnm",
        "rgst_prmr_inf_list[*].cltr_inpr_nm")),
}
# What a source writes over a letter of a name, the words a person's name stands beside, those written onto its end, and
# how the words begin that stand there and look like a name.
MASK = "○◯〇●OoＯ0*＊xX×ㅇ"
BESIDE = "임차인|점유자|소유자|채무자|채권자|세대주|전입자|거주자|임대인|신청인|공유자|권자|지분"
ENDS = "이|가|은|는|을|를|의|과|와|에게|로|으로|도|씨|님"
WORDS = "임차|임대|임하여|조사|정당|정확"


def forms():
    """The rule's forms, each the SQL literal the function's file writes on a line of its own: a registration number, a
    mobile telephone, a date of birth, a year or day of birth beside a name."""
    written = (collect_lane.PLATFORM_ROOT / FUNCTION).read_text(encoding="utf-8")
    return re.findall(r"^\s*('.*'),?$", written, re.MULTILINE)


def question(table):
    """One row: the current documents, those that hold a form and those that hold each. The texts are read before the
    rows are ranked, so none is sorted."""
    column, found = DOCUMENTS[table], forms()
    each = ", ".join(f"count_if(holds[{n}]) AS form_{n}" for n in range(1, len(found) + 1))
    return f"""WITH judged AS MATERIALIZED (SELECT pnu, version_seq, row_state,
    [{', '.join(f'regexp_matches({column}, {form})' for form in found)}] AS holds FROM {{source}}),
newest AS (SELECT * FROM judged QUALIFY rank() OVER (PARTITION BY pnu ORDER BY version_seq DESC) = 1)
SELECT count(*) AS documents, count_if(list_contains(holds, true)) AS held, {each}
FROM newest WHERE row_state IS DISTINCT FROM 'removed'"""


def names(table):
    """`names`: the names each current document says."""
    said = ", ".join(f"json_extract_string({DOCUMENTS[table]}, '$.{path}')" for path in NAMES[table])
    return f"""WITH named AS MATERIALIZED (SELECT pnu, version_seq, row_state, flatten([{said}]) AS names FROM {{source}}),
newest AS (SELECT * FROM named QUALIFY rank() OVER (PARTITION BY pnu ORDER BY version_seq DESC) = 1),
names AS (SELECT pnu, version_seq, unnest(names) AS name FROM newest WHERE row_state IS DISTINCT FROM 'removed')"""


def shapes(table):
    """The names the current documents say: how many are words alone, then the others by what they look like, those with a
    digit first. A word is one letter and a digit a 9; the letter O is kept, for a source may mask with it."""
    return f"""{names(table)},
looks AS (SELECT CASE WHEN regexp_matches(name, '[^가-힣\\s]') THEN regexp_replace(regexp_replace(regexp_replace(name,
    '[가-힣]+', '가', 'g'), '[A-NP-Za-np-z]+', 'A', 'g'), '[0-9]', '9', 'g') END AS shape FROM names WHERE name IS NOT NULL)
SELECT shape, count(*) AS names FROM looks GROUP BY shape
ORDER BY shape IS NOT NULL, contains(shape, '9') DESC, names DESC, shape LIMIT 200"""


def whole(table):
    """How many cases name a person masked, then by field how many of them write a name of the same letters whole: beside
    a word a name stands by, or anywhere. A word that four cases write is a word and not a name (`rare`)."""
    column = DOCUMENTS[table]
    return f"""{names(table)},
masked AS MATERIALIZED (SELECT DISTINCT pnu, version_seq, regexp_replace(name, '[{MASK}]', '_', 'g') AS letters FROM (
    SELECT pnu, version_seq, unnest(regexp_split_to_array(name, '[^가-힣{MASK}]+')) AS name FROM names)
  WHERE regexp_full_match(name, '[가-힣]{{1,2}}[{MASK}]{{1,3}}[가-힣]?')),
documents AS (SELECT pnu, {column} AS document, concat_ws(' ', {column} ->> '$.cases[0].court_office_code',
    {column} ->> '$.cases[0].case_no', {column} ->> '$.items[0].cltr_mng_no') AS own
  FROM {{source}} SEMI JOIN masked USING (pnu, version_seq)),
texts AS MATERIALIZED (SELECT DISTINCT pnu, own, regexp_extract(leaf.fullkey, '([a-z0-9_]+)"?(?:\\[[0-9]+\\])*$', 1) AS field,
    regexp_split_to_array(leaf.value ->> '$', '[^가-힣]+') AS words
  FROM documents, json_tree(document) AS leaf WHERE leaf.type = 'VARCHAR'),
words AS (SELECT pnu, own, field, unnest(words) AS word, unnest(list_prepend('', words)) AS before,
    unnest(words[2:]) AS after FROM texts),
found AS (SELECT DISTINCT own, field, word, regexp_matches(before, '(?:{BESIDE})$')
      OR coalesce(regexp_matches(after, '^(?:{BESIDE})'), false) AS beside
  FROM (SELECT *, regexp_replace(word, '(?:{ENDS})$', '') AS bare FROM words WHERE length(word) BETWEEN 2 AND 7) AS words
  JOIN masked ON masked.pnu = words.pnu AND left(word, 1) = left(letters, 1) AND (word LIKE letters OR bare LIKE letters)
  WHERE NOT regexp_matches(word, '^(?:{WORDS})')),
judged AS (SELECT *, count(DISTINCT own) OVER (PARTITION BY word) < 4 AS rare FROM found)
SELECT 'masked' AS field, count(DISTINCT own) AS cases, NULL AS beside, NULL AS rare FROM texts
UNION ALL SELECT coalesce(field, 'any'), count(DISTINCT own), count(DISTINCT own) FILTER (WHERE beside),
  count(DISTINCT own) FILTER (WHERE rare) FROM judged GROUP BY GROUPING SETS ((), (field))
ORDER BY cases DESC, field"""


def ask(read, log):
    for asked in (question, shapes, whole):
        for table in DOCUMENTS:
            for row in answered(read, NAME, table, asked(table)):
                log(f"{NAME}: " + json.dumps({"table": table, **row}, ensure_ascii=False))
