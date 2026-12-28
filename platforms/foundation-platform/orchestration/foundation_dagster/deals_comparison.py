"""Two questions of production, asked once and deleted with this file and its SQL. `ask`: of one 시도's deals, which are
placed elsewhere by the rules that hang a deal on its place than by the rules in force, and which step between the two
moved each. `ask_years`: which of them move again once a building's approval date that is a year alone tells its year.
contract_check.py asks them beside the checks of a small table, as the reader principal, which writes nothing; what they
read and place stands in a file on the run's own disk. The run's log holds counts and reasons, never a deal, a lot or an
address."""

import contextlib
import json
import pathlib
import re
import tempfile
import time
from functools import partial

from foundation_dagster import door_comparison

NAME = "deals_comparison"
# {step or fragment: its text} of deals_comparison.sql.
TEXT = dict(re.findall(r"^--! ([^\n]+)\n(.*?)(?=^--! |\Z)", pathlib.Path(__file__).with_suffix(".sql").read_text(encoding="utf-8"),
                       re.S | re.M))
# {side: (its rule, the schemas it reads)}, each apart from the one before it in one thing: what moved a deal between
# two of them is that thing. `day` places by the old registers with one row a day; the new ones differ in their door.
SIDES = {
    "old": ("old", "kept.old,kept.main"),
    "day": ("old", "kept.day,kept.old,kept.main"),
    "code": ("new", "kept.code,kept.main"),
    "full": ("new", "kept.full,kept.main"),
    "new": ("new", "kept.new,kept.main"),
    "dated": ("new", "kept.dated,kept.main"),  # `new`, with the years `ask_years` asks of
}


def filled(text, values):
    """`text` with every `@name@` of it filled."""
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
    rule, _ = SIDES[side]
    return filled(TEXT["lots day" if side == "day" else f"lots {rule}"],
                  {"side": side, "numbers": TEXT.get(f"numbers {side}"),
                   "titles": "titles_dated" if side == "dated" else "titles"})


def placed(side, which, carry=""):
    """The statements that place, by `side`, the deals `which` keeps; `carry` leaves what the old rule follows."""
    rule, path = SIDES[side]
    lot, bundle = ("lot", "lots") if rule == "new" else ("pnu", "place_lots")
    return filled(TEXT[f"deals {rule}"], {"side": side, "path": path, "which": which, "scored": TEXT["scored"], "lot": lot,
                                          "lots": bundle, "carry": carry})


def slice_of(which, carry=""):
    """The step that places the deals `which` keeps by both rules, and those that differ by the sides between; of a masked
    one that moved it says how far the land of either rule is what the deal says."""
    differing, unexplained, pairs = TEXT["differing"], TEXT["unexplained deals"], TEXT["pairs"]
    return "".join([
        placed("old", which, carry), placed("new", which), TEXT["met"],
        placed("day", differing), filled(TEXT["twice"], {"side": "day", "pairs": pairs}), TEXT["unexplained"],
        placed("code", unexplained), filled(TEXT["twice"], {"side": "code", "pairs": pairs}),
        placed("full", unexplained), filled(TEXT["fits"], {"pairs": pairs}), TEXT["told"]])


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
            rows = door_comparison.answered(quiet, f"{NAME} {sido} {name}", table, (
                f"FROM {{source}} LIMIT 0) AS q; ATTACH '{work}/kept.duckdb' AS kept; USE kept;\n{made}\n"
                f"SELECT to_json(q)::VARCHAR FROM ({answer}"))
            seconds = round(time.monotonic() - started)
            for row in rows if told else [{"rows": len(rows)}]:
                log(f"{NAME}: " + json.dumps({"sido": sido, "step": name, "seconds": seconds, **row}, ensure_ascii=False))
            return rows

        codes = [row["code"] for row in step("names", filled(TEXT["names"], {"sido": sido}), told=False)]
        step("inputs", filled(TEXT["inputs"], region(codes)))
        yield step


def ask(table, sido, slices, minutes, read, log):
    """What the new rules move in `sido`, asked beside the checks of `table`. The deals that give their lot come first,
    then the masked ones in `slices` drawn by their names' hash, so those done in `minutes` stand for all."""
    began = time.monotonic()
    with opened(table, sido, read, log) as step:
        for side in ("old", "day", "code", "full", "new"):
            step(f"lots {side}", lots(side))
        # First, as the old rule follows a number only when one of these gives it.
        step("deals that give their lot", slice_of(TEXT["written"], TEXT["carry"]))
        done = 0
        while done < slices and time.monotonic() - began < 60 * minutes:
            step(f"masked deals {done + 1}/{slices}", slice_of(filled(TEXT["masked"], {"slices": slices, "at": done})))
            done += 1
        log(f"{NAME}: " + json.dumps({"sido": sido, "step": "ended", "masked slices done": done, "of": slices,
                                      "seconds": round(time.monotonic() - began)}))


def ask_years(table, sido, read, log):
    """What the years move in `sido`, asked beside the checks of `table`: the masked deals of a building, as a land
    deal's scoring reads no year. `known` are those whose lot the sale after the deal tells by itself."""
    with opened(table, sido, read, log) as step:
        step("years", TEXT["years"])
        for side in ("new", "dated"):
            step(f"lots {side}", lots(side))
        step("deals of a building", placed("new", TEXT["built"]) + placed("dated", TEXT["built"])
             + filled(TEXT["told by years"], {"pairs": TEXT["pairs"]}))


# {the table a run names: the question}. Small tables, so that a run can ask one question of one 시도 alone.
ONCE = {"silver.real_transaction_rejected": partial(ask, "silver.real_transaction_rejected", "36", 4, 15),
        "silver.legal_dong_code_change": partial(ask, "silver.legal_dong_code_change", "28", 8, 21),
        "silver.legal_dong_code_current": partial(ask_years, "silver.legal_dong_code_current", "36")}
