"""One question of production, asked once more when 세종 and 인천 are built anew, then deleted with this file and its SQL:
of one 시도's deals, which are placed elsewhere by the rules that hang a deal on its place than by the rules before them,
which step between the two moved each, which of the two is right where the sale after the deal tells its lot by itself,
what the new rules answer otherwise once an area is added exactly and not as doubles, and how often they name the land of
every deal whose land is known without them. contract_check.py asks it beside the checks of a small table, as the reader
principal, which writes nothing; what it reads and places stands in a file on the run's own disk. The run's log holds
counts and reasons, never a deal, a lot or an address."""

import contextlib
import json
import pathlib
import re
import tempfile
import time
from functools import partial

NAME = "deals_comparison"
# {step or fragment: its text} of deals_comparison.sql.
TEXT = dict(re.findall(r"^--! ([^\n]+)\n(.*?)(?=^--! |\Z)", pathlib.Path(__file__).with_suffix(".sql").read_text(encoding="utf-8"),
                       re.S | re.M))
DOUBLE, EXACT = "DOUBLE", "DECIMAL(38, 6)"
# {side: (its rule, the schemas it reads, what it adds an area as)}, each apart from the one before it in one thing: what
# moved a deal between two of them is that thing. `day` places by the old registers with one row a day; the new ones differ
# in their door. `dayx` and `exact` are `day` and `new` with every area added and compared exactly.
SIDES = {
    "old": ("old", "kept.old,kept.main", DOUBLE),
    "day": ("old", "kept.day,kept.old,kept.main", DOUBLE),
    "code": ("new", "kept.code,kept.main", DOUBLE),
    "full": ("new", "kept.full,kept.main", DOUBLE),
    "new": ("new", "kept.new,kept.main", DOUBLE),
    "dayx": ("old", "kept.dayx,kept.old,kept.main", EXACT),
    "exact": ("new", "kept.exact,kept.main", EXACT),
}


def answered(read, name, table, sql):
    """The rows `sql` answers of `table`, `read` as contract_checks reads; NotCounted when it answered none."""
    from foundation_dagster import contract_judge  # reads YAML, which the image's code-versions stage has not

    [answer] = read([(table, sql, None)])
    if answer.get("error") or answer.get("absent"):
        raise contract_judge.NotCounted(f"{name}: {answer.get('error', 'no such table')}")
    return answer["rows"]


def filled(text, values):
    """`text` with every `@name@` of it filled, an area a double where nothing else is said."""
    values = {"area": DOUBLE, **values}
    while names := set(re.findall(r"@([a-z]+)@", text)):
        for name in names:
            text = text.replace(f"@{name}@", str(values[name]))
    return text


def region(codes):
    """What fills the reads of the 동 `codes`: their numbers by range, which a file's statistics can answer, and by 동."""
    ranges = " OR ".join(f"(pnu >= '{at}' AND pnu < '{at}:')" for at in sorted({code[:5] for code in codes}))
    dongs = "('" + "', '".join(codes) + "')"
    return {"dongs": dongs, "scopes": "('" + "', '".join(sorted({code[:2] for code in codes})) + "')",
            "pnu": f"({ranges}) AND substr(pnu, 1, 10) IN {dongs}"}


def lots(side):
    """The step that stands `side`'s registers, for every deal it is asked of."""
    rule, path, area = SIDES[side]
    return filled(TEXT["lots day" if side in ("day", "dayx") else f"lots {rule}"],
                  {"side": side, "path": path, "area": area, "numbers": TEXT.get(f"numbers {side}", TEXT["numbers new"])})


def scoring(side, into="inferred", kept="kept"):
    """What fills the scoring of a masked deal by `side`: the table it fills and what it keeps of the candidates weighed."""
    rule, path, area = SIDES[side]
    lot, bundle, one, weighed = ("lot", "lots", TEXT["once"], "once") if rule == "new" else ("pnu", "place_lots", "", "weighed")
    return {"path": path, "scored": TEXT["scored"], "into": into, "kept": TEXT[kept], "lot": lot, "lots": bundle, "once": one,
            "weighed": weighed, "area": area}


def placed(side, which, carry="", most=5, answers=None):
    """The statements that place, by `side`, the deals `which` keeps, a masked one on `most` candidates, and tell the
    answers as `answers` (`side`'s own); `carry` leaves what the old rule follows."""
    return filled(TEXT[f"deals {SIDES[side][0]}"], {**scoring(side), "side": answers or side, "which": which, "carry": carry,
                                                    "most": most})


def slice_of(which, carry=""):
    """The step that places the deals `which` keeps by both rules, and those that differ by the sides between; of a masked
    one that moved it says how far the land of either rule is what the deal says, and of one no side explains, which land
    either rule lists that the other does not."""
    differing, unexplained, pairs = TEXT["differing"], TEXT["unexplained deals"], TEXT["pairs"]
    return "".join([
        placed("old", which, carry), placed("new", which), TEXT["met"],
        placed("day", differing), filled(TEXT["twice"], {"side": "day", "pairs": pairs}), TEXT["unexplained"],
        placed("code", unexplained), filled(TEXT["twice"], {"side": "code", "pairs": pairs}),
        placed("full", unexplained), filled(TEXT["fits"], {"pairs": pairs}),
        *[placed(side, TEXT["unknown deals"], most=most, answers="listed")
          + filled(TEXT["listed"], {"side": side, "lot": lot, "most": most, "pairs": pairs})
          for side, lot in (("day", "pnu"), ("new", "lot")) for most in (5, 99)],
        placed("dayx", TEXT["unknown deals"]), placed("exact", TEXT["unknown deals"]),
        TEXT["told"]])


def how_right(which):
    """The step that places the deals `which` keeps by the new rule and counts how often it names the land of one whose
    land is known without it: by kind and tier, and by the probability it gave, as the contract's bands are measured."""
    return placed("new", which) + filled(TEXT["how right"], {**scoring("new", "posterior", "posterior"), "pairs": TEXT["pairs"]})


def moved_by_exact_areas():
    """The step that places the deals with a pair of another level once areas are added exactly, by the new rule either way."""
    return "".join([TEXT["crossed"], placed("new", TEXT["crossed deals"], answers="before"),
                    placed("exact", TEXT["crossed deals"], answers="after"), TEXT["moved by exact areas"]])


@contextlib.contextmanager
def opened(table, sido, read, log):
    """The steps of a question of `sido`, asked beside the checks of `table`, once its inputs are read: a line for each
    answer row of a step, as the step ends. A step is a call of its own: a run stopped at its time limit has told every
    one before."""
    def quiet(queries):
        # What DuckDB says of a value it refused is the value.
        return [{**answer, "error": re.sub(r"'[^']*'|\"[^\"]*\"|\d{5,}", "…", answer["error"])[:600]}
                if answer.get("error") else answer for answer in read(queries)]

    with tempfile.TemporaryDirectory(prefix=f"{NAME}-") as work:
        def step(name, text, told=True):
            made, _, answer = text.partition("\n--=\n")
            started = time.monotonic()
            # A question is one SELECT, whose text the publisher closes: this one ends it, runs what the answer needs
            # and opens another.
            rows = answered(quiet, f"{NAME} {sido} {name}", table, (
                f"FROM {{source}} LIMIT 0) AS q; ATTACH '{work}/kept.duckdb' AS kept; USE kept;\n{made}\n"
                f"SELECT to_json(q)::VARCHAR FROM ({answer}"))
            seconds = round(time.monotonic() - started)
            for row in rows if told else [{"rows": len(rows)}]:
                log(f"{NAME}: " + json.dumps({"sido": sido, "step": name, "seconds": seconds, **row}, ensure_ascii=False))
            return rows

        codes = [row["code"] for row in step("names", filled(TEXT["names"], {"sido": sido}), told=False)]
        step("inputs", filled(TEXT["inputs"], region(codes)))
        yield step


def ask(table, sido, slices, minutes, read, log, only=None):
    """What the new rules move in `sido`, asked beside the checks of `table`. The deals that give their lot come first,
    then the masked ones, each in `slices` drawn by their names' hash, as the engine holds a slice's answers in memory;
    the masked ones done in `minutes` stand for all, or those of `only`. Then, of every masked deal, what the new rule's
    own answers owe to how it adds an area, and last how right it is, of the slices `minutes` leaves time for."""
    began = time.monotonic()

    def late():
        return time.monotonic() - began >= 60 * minutes

    def masked(at):
        return filled(TEXT["masked"], {"slices": slices, "at": at})

    asked = tuple(reversed(range(slices))) if only is None else only
    with opened(table, sido, read, log) as step:
        for side in SIDES if asked else ("new", "exact"):
            step(f"lots {side}", lots(side))
        # First and all of them, as the old rule follows a number only when one of these gives it.
        for at in range(slices) if asked else ():
            step(f"deals that give their lot {at + 1}/{slices}",
                 slice_of(filled(TEXT["written"], {"slices": slices, "at": at}), TEXT["carry"]))
        done = {"masked slices done": 0, "slices weighed both ways": 0, "slices judged": 0}
        for at in asked:
            if late():
                break
            step(f"masked deals {at + 1}/{slices}", slice_of(masked(at)))
            done["masked slices done"] += 1
        step("lots both", TEXT["lots both"])
        for at in range(slices):
            if late():
                break
            step(f"pairs weighed both ways {at + 1}/{slices}",
                 filled(TEXT["edges"], {"path": "kept.both,kept.main", "which": masked(at), "pairs": TEXT["pairs"]}))
            done["slices weighed both ways"] += 1
        step("moved by exact areas", moved_by_exact_areas())
        step("the edge itself", TEXT["the edge itself"])
        for at in range(slices):
            if late():
                break
            step(f"how right {at + 1}/{slices}", how_right(masked(at)))
            done["slices judged"] += 1
        if done["slices judged"]:
            step("how right by kind", TEXT["how right by kind"])
            step("how right by probability", TEXT["how right by probability"])
        log(f"{NAME}: " + json.dumps({"sido": sido, "step": "ended", **done, "of": slices,
                                      "seconds": round(time.monotonic() - began)}))


# {the table a run names: the question}. Small tables, so that a run can ask of one 시도 alone. 인천's eight masked slices
# pass a run's time limit, and its sixth stands for them.
ONCE = {"silver.real_transaction_rejected": partial(ask, "silver.real_transaction_rejected", "36", 4, 15),
        "silver.legal_dong_code_change": partial(ask, "silver.legal_dong_code_change", "28", 8, 20, only=(5,))}
