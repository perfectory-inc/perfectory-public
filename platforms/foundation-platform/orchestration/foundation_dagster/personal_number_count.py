"""One question of production, asked before the nation's documents are baked and deleted with this file: do the free
texts the documents carry hold a person's number: a resident number, a birth date or a telephone of their own? Every
row a table ever held is asked. The run's log holds counts and what the texts look like, a letter of each word and every
digit hidden, never a text itself."""

import json
from functools import partial

from foundation_dagster.door_comparison import answered

NAME = "personal_number_count"
TEXTS = {
    "silver.land_use_plan": "remark",
    "silver.real_transaction": "building_name",
    "silver.building_maintenance_regular_inspection_history": "inspection_agency_name",
}
DAY = "(?:0[1-9]|1[0-2])(?:0[1-9]|[12][0-9]|3[01])"
# A company's number has the shape of a resident's: what is counted is what a person must look at.
NUMBERS = {
    "resident": rf"(?:^|[^0-9])[0-9]{{2}}{DAY}\s?[-‐‑–—−]\s?(?:[1-8][0-9]{{6}}(?:[^0-9]|$)|[1-8]?\s?[*●○◯xX])",
    "birth": rf"생\s?년\s?월\s?일|(?:19|20)[0-9]{{2}}\s?[.\-/년]\s?[0-9]{{1,2}}\s?[.\-/월]\s?[0-9]{{1,2}}\s?[.일]?\s?생"
             rf"|(?:^|[^0-9])[0-9]{{2}}{DAY}\s?생",
    "telephone": r"(?:^|[^0-9])01[016789][\s.)\-–—]{0,3}[0-9]{3,4}[\s.\-–—]{0,3}[0-9]{4}(?:[^0-9]|$)",
}
SHOWN = 100


def question(column):
    """The rows and the texts of `column`, all and by the number they hold, then what those look like."""
    held = " ".join(f"WHEN regexp_matches({column}, '{shape}') THEN '{number}'" for number, shape in NUMBERS.items())
    return f"""WITH texts AS (SELECT {column}, count(*) AS n FROM {{source}} WHERE trim({column}) <> '' GROUP BY 1),
judged AS MATERIALIZED (SELECT n, CASE {held} END AS number, hash({column}) AS any_order,
    regexp_replace(regexp_replace({column}, '([가-힣])[가-힣]([가-힣]?)', '\\1○\\2', 'g'), '[0-9]', '0', 'g') AS looks
  FROM texts),
shown AS (SELECT * FROM judged WHERE number IS NOT NULL
  QUALIFY row_number() OVER (PARTITION BY number ORDER BY n DESC, any_order) <= {SHOWN})
SELECT coalesce(number, 'none') AS number, NULL AS looks, CAST(sum(n) AS BIGINT) AS rows, count(*) AS texts
  FROM judged GROUP BY ALL
UNION ALL SELECT number, looks, CAST(sum(n) AS BIGINT), count(*) FROM shown GROUP BY ALL
ORDER BY number, looks NULLS FIRST"""


def ask(table, read, log):
    column = TEXTS[table]
    for row in answered(read, NAME, table, question(column)) or [{"rows": 0}]:
        log(f"{NAME}: " + json.dumps({"table": table, "column": column, **row}, ensure_ascii=False))


# {the table a run names: the question of it}.
ONCE = {table: partial(ask, table) for table in TEXTS}
