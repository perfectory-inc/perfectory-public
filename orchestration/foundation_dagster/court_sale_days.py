"""Whether the court load missed a sale day: one check of the court auction load's contract step.

The site says a day's outcome for a short while only: a case's answer names the last day held and the coming one, and
the notices are listed by month. A day no run asked for in time is gone from both, and nothing else says so. So the two
are held to each other: every day past that some court published a sale of has results in the cases' answers, and every
day with results has a notice. No number says how many are too few: a day without one of the two in the whole country was
missed, or was called off everywhere.

The check says the rest in its metadata, by day: the properties told of (`told`), those with a result (`held`), and the
properties with a result at a court whose notice of the day is not held (`unpublished`). A property told of without a
result was called off (the site keeps its day and says no result) or was not asked about: the days around tell which.
"""

import datetime
import json

CHECK = "sale_days_whole"
SCHEDULE, NOTICE = "silver.court_auction_case_schedule", "silver.court_auction_sale_notice"
# A month of days, up to the newest whose results two nights had the time to ask for.
FIRST, LAST = datetime.timedelta(days=31), datetime.timedelta(days=3)
KST = datetime.timezone(datetime.timedelta(hours=9))

# Every version of a row counts, not its current one alone: what was said of a day stays said. 01 is a sale day.
HELD_SQL = ("SELECT CAST(schedule_date AS VARCHAR) AS day, court_office_code AS court, count(*) AS told, "
            "count(*) FILTER (WHERE held) AS held FROM (SELECT court_office_code, case_no, property_seq, schedule_date, "
            "bool_or(list = 'held') AS held FROM {{source}} WHERE schedule_kind_code = '01' "
            "AND schedule_date BETWEEN DATE '{first}' AND DATE '{last}' GROUP BY ALL) GROUP BY ALL")
NOTICE_SQL = ("SELECT DISTINCT CAST(sale_date AS VARCHAR) AS day, court_office_code AS court FROM {{source}} "
              "WHERE sale_date BETWEEN DATE '{first}' AND DATE '{last}'")


def specs(tables, key_of):
    """The check of a lane that writes the schedule; not blocking, as what did load is right."""
    from dagster import AssetCheckSpec

    return [AssetCheckSpec(CHECK, asset=key_of(SCHEDULE), description=(
        "Every sale day some court published has results, and every day with results has a notice "
        "(court_sale_days.py)."))] * (SCHEDULE in tables)


def check(read, publish, today=None):
    """Counts both tables as the run left them and publishes the check; nothing while one is not there yet."""
    today = today or datetime.datetime.now(KST).date()
    asked = {"first": today - FIRST, "last": today - LAST}
    schedule, notice = read([(SCHEDULE, HELD_SQL.format(**asked), None), (NOTICE, NOTICE_SQL.format(**asked), None)])
    if schedule.get("absent") or notice.get("absent"):
        return
    if error := schedule.get("error") or notice.get("error"):
        from foundation_dagster import contract_judge

        raise contract_judge.NotCounted(f"the sale days could not be counted: {error}")
    published = {(row["day"], row["court"]) for row in notice["rows"]}
    days = {}
    for row in schedule["rows"]:
        day = days.setdefault(row["day"], {"told": 0, "held": 0, "unpublished": 0})
        told, held = int(row["told"]), int(row["held"])
        day["told"] += told
        day["held"] += held
        day["unpublished"] += held * ((row["day"], row["court"]) not in published)
    missed = sorted({day for day, _ in published} ^ {day for day, each in days.items() if each["held"]})
    publish(SCHEDULE, CHECK, not missed, "WARN", {
        # The alarm names what a check names so (findings.NAMES).
        "days": json.dumps(dict(sorted(days.items()))), **({"names": ", ".join(missed)} if missed else {})})
