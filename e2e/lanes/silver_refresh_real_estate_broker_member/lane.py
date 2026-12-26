"""Two days' files of an office's staff: each listed, exported and committed in its turn. Then the lane's code changes, and
what the old code left stays: its exports and Dagster's records of them. The commit started alone ends as a failure, and
the three steps read the newest file again and commit what they read now, not the old export.

No image holds two codes, so the file is what changes: the name the old export holds is not the one a new read finds."""

import csv
import io
import zipfile

TABLE = "silver.real_estate_broker_member"
FIRST, SECOND = "20261201", "20261202"
HEADER = ["법정동코드", "법정동명", "등록번호", "사업자상호", "중개업자명", "중개업자종별코드", "중개업자종별명", "자격증번호", "자격증취득일",
          "직위구분코드", "직위구분명", "데이터기준일자"]


def file(day, assistant):
    """The provider's ZIP of `day`: a broker, and an assistant it gives twice."""
    office, on = ["99999", "가상도 가상시", "99999-2026-00001", "합성 중개사무소"], f"{day[:4]}-{day[4:6]}-{day[6:]}"
    helper = [*office, assistant, "4", "중개보조원", "", "", "04", "일반", on]
    text = io.StringIO()
    csv.writer(text, quoting=csv.QUOTE_ALL).writerows(
        [HEADER, [*office, "가상 대표", "2", "공인중개사", "99-2026-00001", "2026-01-02", "01", "대표", on], helper, helper])
    packed = io.BytesIO()
    with zipfile.ZipFile(packed, "w", zipfile.ZIP_DEFLATED) as archive:
        archive.writestr(f"AL_D172_00_{day}.csv", text.getvalue().encode("euc-kr"))
    return packed.getvalue()


def key(day):
    return f"bronze/source=vworldkr__real_estate_broker/{day}DS99991-1.zip"


def staff(assistant):
    return {TABLE: [{"member_name": "가상 대표", "source_row_count": None}, {"member_name": assistant, "source_row_count": 2}]}


ENVIRONMENT = {}
BRONZE = {key(FIRST): (FIRST, file(FIRST, "가상 하나")), key(SECOND): (SECOND, file(SECOND, "가상 둘"))}
RUNS = [
    {"summary": {"committed": [FIRST, SECOND], "waits_for_export": None}, "rows": staff("가상 둘")},
    {"code": "new", "bronze": {key(SECOND): file(SECOND, "가상 셋")}, "alone": True, "fails": True, "rows": staff("가상 둘")},
    {"code": "new", "summary": {"committed": [SECOND], "waits_for_export": None}, "rows": staff("가상 셋")},
]


def rows():
    return {}
