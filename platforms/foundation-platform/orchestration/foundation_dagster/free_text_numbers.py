"""One question of production, asked before the nation's documents are baked and deleted with this file: do the free
texts the documents carry hold a person's number? Every row a table ever held is asked, by each form of the rule the
auction documents are built with (personal_number_count.forms). The run's log holds counts and what the texts look like,
a letter of each word and every digit hidden, never a text itself."""

import json
from functools import partial

from foundation_dagster.door_comparison import answered
from foundation_dagster.personal_number_count import forms

NAME = "free_text_numbers"
TEXTS = {
    "silver.land_use_plan": "remark",
    "silver.real_transaction": "building_name",
    "silver.building_maintenance_regular_inspection_history": "inspection_agency_name",
}
# How many of the texts that hold a form are shown: a company's number has the shape of a person's, so each is looked at.
SHOWN = 100


def question(column):
    """The rows and the texts of `column` by the first form they hold, 0 for none, then what those look like."""
    held = " ".join(f"WHEN regexp_matches({column}, {form}) THEN {number}" for number, form in enumerate(forms(), 1))
    return f"""WITH texts AS (SELECT {column}, count(*) AS n FROM {{source}} WHERE trim({column}) <> '' GROUP BY 1),
judged AS MATERIALIZED (SELECT n, CASE {held} ELSE 0 END AS form, hash({column}) AS any_order,
    regexp_replace(regexp_replace({column}, '([가-힣])[가-힣]([가-힣]?)', '\\1○\\2', 'g'), '[0-9]', '0', 'g') AS looks
  FROM texts),
shown AS (SELECT * FROM judged WHERE form > 0
  QUALIFY row_number() OVER (PARTITION BY form ORDER BY n DESC, any_order) <= {SHOWN})
SELECT form, NULL AS looks, CAST(sum(n) AS BIGINT) AS rows, count(*) AS texts FROM judged GROUP BY ALL
UNION ALL SELECT form, looks, CAST(sum(n) AS BIGINT), count(*) FROM shown GROUP BY ALL
ORDER BY form, looks NULLS FIRST"""


def ask(table, read, log):
    column = TEXTS[table]
    for row in answered(read, NAME, table, question(column)) or [{"rows": 0}]:
        log(f"{NAME}: " + json.dumps({"table": table, "column": column, **row}, ensure_ascii=False))


# {the table a run names: the question of it}.
ONCE = {table: partial(ask, table) for table in TEXTS}
