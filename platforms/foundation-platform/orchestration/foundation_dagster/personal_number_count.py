"""One question of production, asked when the auction documents are built again and before a reader sees them, and
deleted with this file: how many of them hold a person's number or home? Each form of the rule they are built with
(datasets/functions/personal_numbers_hidden.sql) and a name with a home after it is looked for alone, in the current
documents and in an invented text that holds it: a table `passed` that has documents, none that holds one, and every
invented text found. A digit the rule of the names (person_name.sql) left in one, or a letter its source masks, is told
by what the name looks like. Of the masked names it is asked whether another field of the document says them whole. The
log holds counts and shapes, never a text or a name."""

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
# The fields each document says a person's name in, alone or in a list.
NAMES = {"gold.parcel_court_auction": "names|name|appraiser_name",
         "gold.parcel_public_auction": "apsl_appr_nm|acpm_prpt_bond_dcl_flnm|cltr_inpr_nm|acpm_prpt_ocpy_irps_flnm"}
# What a source writes over a letter of a name, the words a person's name stands beside, those written onto its end, and
# how the words begin that stand there and look like a name.
MASK = "○◯〇●OoＯ0*＊xX×ㅇ"
BESIDE = "임차인|점유자|소유자|채무자|채권자|세대주|전입자|거주자|임대인|신청인|공유자|권자|지분"
ENDS = "이|가|은|는|을|를|의|과|와|에게|로|으로|도|씨|님"
WORDS = "임차|임대|임하여|조사|정당|정확"
# A name with a home after it, by the rule a page of a paper is judged by (at_home of the document_text job): what the
# person is to the case, the name, then the home beside it or on the next line, whose break is two letters in a JSON
# text. A company or a place is told by how its name ends.
AT_HOME = (rf"(?:{BESIDE}|권리자|수익자|위탁자) +([가-힣]{{2,4}})(?: +[0-9○]{{6}} ?- ?[0-9○*●xX]+)? *"
           r'(?:\\n(?:[^"\\]{0,24}[^"\\가-힣])?| +)'
           "(?:(?:서울|부산|대구|인천|광주|대전|울산|세종|경기|강원|충청|충북|충남|전라|전북|전남|경상|경북|경남|제주)[가-힣]{0,6}"
           "|[가-힣]{1,4}[시군]) +[가-힣0-9]+[시군구읍면동로길](?:[^가-힣]|$)")
COMPANY = "(?:은행|회사|조합|금고|신탁|공사|공단|보험|.시|.군)$"
# The field that says a telephone other than a mobile one: an office's, which its source writes for the reader to call.
OFFICE = (r'"([a-z0-9_]+)": ?"(?:(?:[^"\\]|\\.)*?(?:[^"\\0-9-]|\\.))?'
          "(?:0(?:2|[3-6][0-9]|70|80)[ .)-]{1,3}[0-9]{3,4}[ .-]{1,3}[0-9]{4}|1[5-8][0-9]{2}[ -][0-9]{4})(?:[^0-9-]|$)")
# A text of a JSON document, or a list of them. What a document says is taken by it and by no JSON function: json_tree
# writes the whole document beside each of its values, 1.4 GB for 27 of 126 KB, and a path parses 2,048 of them at once.
TEXTS = r'(\[(?:"(?:[^"\\]|\\.)*"(?:, ?)?)*\]|"(?:[^"\\]|\\.)*")'
# What is looked for, an invented text each: the forms in their order, then the home.
INVENTED = ("임차인 홍길동 999999-9******", "연락처 010-9999-9999", "1999. 9. 9.생", "홍길동(990909)",
            "채무자 홍길동 서울특별시 합성구 합성로 99")


def forms():
    """The rule's forms, each the SQL literal the function's file writes on a line of its own: a registration number, a
    mobile telephone, a date of birth, a year or day of birth beside a name."""
    written = (collect_lane.PLATFORM_ROOT / FUNCTION).read_text(encoding="utf-8")
    return re.findall(r"^\s*('.*'),?$", written, re.MULTILINE)


def question(table):
    """One row: the current documents, those that hold anything looked for (`held`) and those that hold each, the
    invented texts and those found, whether the table passed, and by field the documents that say an office's telephone.
    The texts are read before the rows are ranked, so none is sorted."""
    looked = {f"form_{n}": f"regexp_matches(document, {form})" for n, form in enumerate(forms(), 1)}
    looked["home"] = f"""len(list_filter(regexp_extract_all(document, '{AT_HOME}', 1),
        lambda name: NOT regexp_matches(name, '{COMPANY}'))) > 0"""
    each = ", ".join(f"count_if(made IS NULL AND holds[{n}]) AS {name}" for n, name in enumerate(looked, 1))
    invented = ", ".join(f"({n}, '{said}')" for n, said in enumerate(INVENTED, 1))
    return f"""WITH texts AS (SELECT pnu, version_seq, row_state, {DOCUMENTS[table]} AS document, NULL AS made FROM {{source}}
  UNION ALL SELECT said, 1, NULL, CAST(to_json({{'said': said}}) AS VARCHAR), made FROM (VALUES {invented}) AS invented (made, said)),
judged AS MATERIALIZED (SELECT pnu, version_seq, row_state, made, [{', '.join(looked.values())}] AS holds,
    list_distinct(regexp_extract_all(document, '{OFFICE}', 1)) AS offices FROM texts),
newest AS (SELECT * FROM judged QUALIFY rank() OVER (PARTITION BY pnu ORDER BY version_seq DESC) = 1)
SELECT count_if(made IS NULL) AS documents, count_if(made IS NULL AND list_contains(holds, true)) AS held, {each},
  {len(INVENTED)} AS invented, count_if(holds[made]) AS found, documents > 0 AND held = 0 AND found = invented AS passed,
  list_aggregate(flatten(list(offices)), 'histogram') AS offices
FROM newest WHERE row_state IS DISTINCT FROM 'removed'"""


def names(table):
    """`names`: the names each current document says."""
    return f"""WITH named AS MATERIALIZED (SELECT pnu, version_seq, row_state, regexp_extract_all(array_to_string(
    regexp_extract_all({DOCUMENTS[table]}, '"(?:{NAMES[table]})": ?{TEXTS}', 1), ' '), '"([^"]*)"', 1) AS names FROM {{source}}),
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
    own = ", ".join(f"""regexp_extract(document, '"{of}": ?\\[.*?"{number}": ?"([^"]*)"', 1)""" for of, number in (
        ("cases", "court_office_code"), ("cases", "case_no"), ("items", "cltr_mng_no")))
    return f"""{names(table)},
masked AS MATERIALIZED (SELECT DISTINCT pnu, version_seq, regexp_replace(name, '[{MASK}]', '_', 'g') AS letters FROM (
    SELECT pnu, version_seq, unnest(regexp_split_to_array(name, '[^가-힣{MASK}]+')) AS name FROM names)
  WHERE regexp_full_match(name, '[가-힣]{{1,2}}[{MASK}]{{1,3}}[가-힣]?')),
documents AS (SELECT pnu, {DOCUMENTS[table]} AS document FROM {{source}} SEMI JOIN masked USING (pnu, version_seq)),
texts AS MATERIALIZED (SELECT DISTINCT pnu, own, field, regexp_split_to_array(said, '[^가-힣]+') AS words FROM (
    SELECT pnu, concat_ws(' ', {own}) AS own, unnest(regexp_extract_all(document, '"([a-z0-9_]+)": ?{TEXTS}', 1)) AS field,
      unnest(regexp_extract_all(document, '"([a-z0-9_]+)": ?{TEXTS}', 2)) AS said FROM documents)),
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
