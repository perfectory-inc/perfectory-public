"""A register's full file and a day's changes laid on it, then the next day's alone, then all of them again under new code.
The last commits under the changes' name, for the full file by itself is older than the days the table holds; every row
is then the new code's, whether a day named it or not. Then a full file older than all of them: read by no run but the one
that names it, which leaves every row a reader finds as it was, and the day after is laid on them as ever.

A person then asks of the rows a reader finds alone: a table the lane reads too, a file of the machine and a setting are
refused. An answer kept is a table of the next question.

No image holds two codes, so the files are what changes: the new ones say another owner, leave out a parcel the old code
kept (5) and hold one it did not read (6)."""

import csv
import io
import zipfile

TABLE = "silver.land_forest_register"
CURRENT = f"{TABLE}__current"
OLDER, FULL, DAY, NEXT, LAST = "20261101", "20261201", "20261203", "20261204", "20261205"
HEADER = ["고유번호", "법정동코드", "법정동명", "지번", "대장구분코드", "대장구분명", "지목코드", "지목명", "면적", "소유구분코드",
          "소유구분명", "소유(공유)인수", "축척구분코드", "축척구분명", "데이터기준일자", "원천시도시군구코드"]


def pnu(lot):
    return f"99999000002{lot:04}0000"


def line(day, lot, owner):
    """A parcel as `owner` has it, or its key alone when nobody does."""
    said = ["05", "임야", "10", "01", owner, "1", "03", "6000분의1"] if owner else [""] * 8
    return [pnu(lot), "9999900000", "가상도 가상시", f"산{lot}", "2", "임야대장", *said, f"{day[:4]}-{day[4:6]}-{day[6:]}", "99999"]


def packed(member, lines):
    text = io.StringIO()
    csv.writer(text).writerows(lines)
    file = io.BytesIO()
    with zipfile.ZipFile(file, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr(member, text.getvalue().encode("euc-kr"))
    return file.getvalue()


def full(owners, day=FULL):
    return packed(f"AL_D003_99_{day}.csv", [HEADER, *(line(day, lot, owner) for lot, owner in owners.items())])


def changes(day, first, said):
    """The provider's file of `day`: the full one's columns, and before the last the change's number and its kind."""
    def changed(cells, number, kind):
        return [*cells[:-1], number, kind, cells[-1]]
    header = ["지목" if name == "지목명" else name for name in HEADER]
    return packed(f"CH_D003_00_{day}.csv", [
        changed(header, "변동순번", "입력구분"),
        *(changed(line(day, lot, owner), number, kind) for number, (lot, kind, owner) in enumerate(said, first))])


def key(day):
    return f"bronze/source=vworldkr__land_forest/{day}DS99991-1.zip"


def owned(owners):
    return {TABLE: [{"pnu": pnu(lot), "ownership_kind_name": owner} for lot, owner in owners.items()]}


REBUILT = {1: "새 하나", 2: "새 셋", 4: "새 둘", 6: "새 하나", 7: "새 셋"}
AT_LAST = {**REBUILT, 1: "넷", 8: "넷"}
ASKS = [{"tables": [CURRENT], "questions": [
    (f"SELECT count(*) AS n FROM lakehouse.{CURRENT}", [{"n": len(AT_LAST)}]),
    ("SELECT count(*) AS n FROM lakehouse.silver.legal_dong_code", None),
    ("SELECT count(*) AS n FROM read_text('/etc/hostname')", None),
    ("SET lock_configuration = false", None),
    (f"SELECT count(DISTINCT pnu) AS n FROM lakehouse.{CURRENT}", [{"n": len(AT_LAST)}]),
]}, {"tables": [CURRENT], "keep": "e2e", "questions": [
    (f"SELECT * FROM lakehouse.{CURRENT}", [{"rows": len(AT_LAST)}]),
]}, {"tables": [], "questions": [
    ("SELECT count(DISTINCT pnu) AS n FROM kept('e2e/*')", [{"n": len(AT_LAST)}]),
    ("SELECT count(*) AS n FROM kept('e2e/2')", None),
]}]
ENVIRONMENT = {}
BRONZE = {
    key(FULL): (FULL, full({1: "하나", 2: "하나", 3: "하나", 5: "하나"})),
    key(DAY): (DAY, changes(DAY, 1, [(2, "U", "둘"), (4, "I", "둘"), (5, "U", "둘")])),
}
RUNS = [
    {"summary": {"committed": [FULL, f"{FULL}n{DAY}n00001"], "waits_for_export": None},
     "rows": owned({1: "하나", 2: "둘", 3: "하나", 4: "둘", 5: "둘"})},
    {"bronze": {key(NEXT): (NEXT, changes(NEXT, 4, [(3, "D", None), (2, "U", "셋"), (7, "I", "셋")]))},
     "summary": {"committed": [f"{FULL}n{NEXT}n00002"], "waits_for_export": None},
     "rows": owned({1: "하나", 2: "셋", 4: "둘", 5: "둘", 7: "셋"})},
    {"code": "new",
     "bronze": {key(FULL): full({1: "새 하나", 2: "새 하나", 3: "새 하나", 6: "새 하나"}),
                key(DAY): changes(DAY, 1, [(2, "U", "새 둘"), (4, "I", "새 둘")]),
                key(NEXT): changes(NEXT, 4, [(3, "D", None), (2, "U", "새 셋"), (7, "I", "새 셋")])},
     "summary": {"committed": [FULL, f"{FULL}n{NEXT}n00002"], "waits_for_export": None},
     "rows": owned(REBUILT)},
    # Parcel 8 is in the older file alone, 3 and 5 ended since.
    {"code": "new", "bronze": {key(OLDER): (OLDER, full({1: "옛", 3: "옛", 5: "옛", 8: "옛"}, OLDER))},
     "summary": {"committed": [], "waits_for_export": None}, "rows": owned(REBUILT)},
    {"code": "new", "past": [OLDER], "summary": {"committed": [OLDER], "waits_for_export": None}, "rows": owned(REBUILT)},
    {"code": "new", "bronze": {key(LAST): (LAST, changes(LAST, 7, [(8, "I", "넷"), (1, "U", "넷")]))},
     "summary": {"committed": [f"{FULL}n{LAST}n00003"], "waits_for_export": None},
     "rows": owned(AT_LAST), "asks": ASKS},
]


def rows():
    return {"silver.legal_dong_code": [{
        "region_cd": "9900000000", "full_name": "가상도", "status": "존재", "snapshot_date": "2026-12-01",
        "source_record_id": "e2e", "ingested_at_utc": "2026-12-01T00:00:00Z"}]}
