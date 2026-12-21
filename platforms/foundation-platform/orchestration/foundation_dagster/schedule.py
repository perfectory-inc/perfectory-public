"""When a run that keeps time starts: no person picks an hour (owner 2026-12-21).

A schedule is declared once, in config/aws-platform.contract.json, as how often (`every`: `day`, `hour`, `<n> hours`
or `<n> minutes`) and, only where the source has a real reason, the window it must start in (`window`: `from` an hour
of the day, or `from_hour_of` a contract value that is one, for `hours`, in `timezone`). The minute is the declaration's
own: a digest of where it is in the contract, the way Jenkins spreads `H` over a job's name, so the lanes spread over
the day and keep their minute from release to release. A start that follows a table's day (`at`: the table
contract's own day) takes that. A load starts when its inputs change and needs none.
"""

import hashlib

DAY_MINUTES = 24 * 60
UNITS = {"minutes": 1, "minute": 1, "hours": 60, "hour": 60, "day": DAY_MINUTES}


def every_minutes(every):
    """The minutes `every` (`day`, `hour`, `<n> hours`, `<n> minutes`) names; ValueError for any other, or for an
    interval that does not divide the hour or the day it repeats in."""
    count, _, unit = every.strip().rpartition(" ")
    if unit not in UNITS or (count and not count.isdigit()):
        raise ValueError(f"every {every!r}: not day, hour, <n> hours or <n> minutes")
    minutes = int(count or 1) * UNITS[unit]
    if not 0 < minutes <= DAY_MINUTES or (minutes < 60 and 60 % minutes) or (minutes >= 60 and DAY_MINUTES % minutes):
        raise ValueError(f"every {every!r} does not divide the hour or the day")
    return minutes


def placed(name, declared, value_of):
    """(cron, timezone) of the declaration `declared` named `name` (its place in the contract); `value_of` reads a
    contract value (`from_hour_of`)."""
    minutes = every_minutes(declared["every"])
    if "at" in declared:
        day = value_of(declared["at"])
        return day["cron"], day["timezone"]
    spread = int.from_bytes(hashlib.sha256(name.encode("utf-8")).digest()[:8], "big")
    window = declared.get("window")
    if window is not None:
        if minutes != DAY_MINUTES:
            raise ValueError(f"{name}: a window is for a daily start")
        start = value_of(window["from_hour_of"]) if "from_hour_of" in window else window["from"]
        if isinstance(start, bool) or not isinstance(start, int) or not 0 <= start < 24:
            raise ValueError(f"{name}: the window starts at no hour of the day")
        if not 0 < window["hours"] <= 24:
            raise ValueError(f"{name}: a window lasts 1 to 24 hours")
        at = (start * 60 + spread % (window["hours"] * 60)) % DAY_MINUTES
        return f"{at % 60} {at // 60} * * *", window["timezone"]
    if minutes == DAY_MINUTES:
        at = spread % DAY_MINUTES
        return f"{at % 60} {at // 60} * * *", "UTC"
    if minutes < 60:
        return f"{spread % minutes}-59/{minutes} * * * *", "UTC"
    hours = minutes // 60
    hour = "*" if hours == 1 else f"{(spread // 60) % hours}-23/{hours}"
    return f"{spread % 60} {hour} * * *", "UTC"


def declared(document):
    """A copy of `document` with each declaration as written: without the `cron` and `timezone` resolve placed."""
    if isinstance(document, dict):
        if "every" in document:
            return {key: value for key, value in document.items() if key not in ("cron", "timezone")}
        return {key: declared(value) for key, value in document.items()}
    if isinstance(document, list):
        return [declared(value) for value in document]
    return document


def resolve(document, value_of, path=""):
    """`document` with every declaration in it (a mapping with `every`) given its `cron` and `timezone`, in place."""
    if isinstance(document, dict):
        if "every" in document:
            document["cron"], document["timezone"] = placed(path, document, value_of)
            return document
        for key, value in document.items():
            resolve(value, value_of, f"{path}/{key}")
    elif isinstance(document, list):
        for index, value in enumerate(document):
            resolve(value, value_of, f"{path}/{index}")
    return document
