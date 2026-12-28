"""One question of production, asked before the nation's documents are baked and deleted with this file: do three free
texts the parcel documents carry name a person? Every row a table ever held is asked, by the rule the building folders
empty such a text with (datasets/functions/names_a_person.sql). It takes some ordinary words for names, so its count is
of what a person must look at: the run's log holds counts and what the texts look like, a letter of each word and every
digit hidden, never a text itself."""

import json
import re
from functools import partial

from foundation_dagster import collect_lane
from foundation_dagster.door_comparison import answered

NAME = "name_count"
FUNCTION = "datasets/functions/names_a_person.sql"
WORDS = "config/person-name-words.contract.json"
# {table: (its column, what the rule reads of it)}. An architect's office joins its own word to a name, which the rule,
# made for buildings, would read as a name and a shed (건 + 축사), or not at all.
TEXTS = {
    "silver.land_use_plan": ("remark", "remark"),
    "silver.real_transaction": ("building_name", "building_name"),
    "silver.building_maintenance_regular_inspection_history": (
        "inspection_agency_name", "replace(inspection_agency_name, '건축사사무소', ' ')"),
}
# How many of the texts are shown, the commonest of those the rule takes and any of the rest: what it missed is there.
TAKEN, PASSED = 300, 60


def names_a_person(text):
    """The rule over `text`: the function's own body, for a question is one SELECT and makes no function."""
    root = collect_lane.PLATFORM_ROOT
    written = (root / FUNCTION).read_text(encoding="utf-8")
    words = (root / WORDS).read_text(encoding="utf-8").replace("'", "''")
    [body] = re.findall(r"CREATE OR REPLACE MACRO names_a_person\(said\) AS (.*);\s*\Z", written, re.DOTALL)
    return re.sub(r"\bsaid\b", lambda _: text, body.replace("@person_name_words@", f"('{words}'::JSON)"))


def question(table):
    """The rows of `table` that hold a text and the texts, taken and passed, then what they look like."""
    column, text = TEXTS[table]
    return f"""WITH texts AS (SELECT {column}, count(*) AS n FROM {{source}} WHERE trim({column}) <> '' GROUP BY 1),
judged AS MATERIALIZED (SELECT n, ({names_a_person(text)}) AS taken, hash({column}) AS any_order,
    regexp_replace(regexp_replace({column}, '([가-힣])[가-힣]([가-힣]?)', '\\1○\\2', 'g'), '[0-9]', '0', 'g') AS looks
  FROM texts),
shown AS (SELECT * FROM judged
  QUALIFY row_number() OVER (PARTITION BY taken ORDER BY if(taken, -n, 0), any_order) <= if(taken, {TAKEN}, {PASSED}))
SELECT taken, NULL AS looks, CAST(sum(n) AS BIGINT) AS rows, count(*) AS texts FROM judged GROUP BY taken
UNION ALL SELECT taken, looks, CAST(sum(n) AS BIGINT), count(*) FROM shown GROUP BY taken, looks
ORDER BY taken DESC, looks NULLS FIRST"""


def ask(table, read, log):
    rows = answered(read, NAME, table, question(table))
    if not rows:
        log(f"{NAME}: " + json.dumps({"table": table, "rows": 0}))
    for row in rows:
        log(f"{NAME}: " + json.dumps({"table": table, **row}, ensure_ascii=False))


# {the table a run names: the question of it}.
ONCE = {table: partial(ask, table) for table in TEXTS}
