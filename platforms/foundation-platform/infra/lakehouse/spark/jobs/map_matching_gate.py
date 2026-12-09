"""The matching gate the administrative boundary bake passes first (root ADR-0113 §7).

A bake is refused when a unit would reach the map without its place or its identity. The check
returns counts per reason and a sample, so the refusal says exactly what is wrong; an empty
`violations` is a pass. Pure Python over plain values: the served-Gold job feeds it from the
lakehouse. The parcel and attribute checks the parcel bake passed are shelved (root ADR-0645 §8).
"""

from __future__ import annotations

import collections
from dataclasses import dataclass, field
from typing import Iterable, Mapping

EXISTS = "존재"
# An id that disappears between two served snapshots of the administrative layer means a place left
# the map; renumbering never does that (ids are carried). Tolerated: none.
MAX_VANISHED_ADMIN_IDS = 0
SAMPLE = 20
@dataclass
class GateReport:
    checked: int = 0
    violations: dict[str, list[str]] = field(default_factory=lambda: collections.defaultdict(list))
    allowed: dict[str, int] = field(default_factory=lambda: collections.defaultdict(int))

    def refuse(self, reason: str, item: str) -> None:
        self.violations[reason].append(item)

    def allow(self, reason: str) -> None:
        self.allowed[reason] += 1

    @property
    def passed(self) -> bool:
        return not any(self.violations.values())

    def as_dict(self) -> dict:
        found = {
            "passed": self.passed,
            "checked": self.checked,
            "violations": {r: {"count": len(v), "sample": sorted(v)[:SAMPLE]} for r, v in sorted(self.violations.items()) if v},
            "allowed": dict(sorted(self.allowed.items())),
        }
        return found

    def message(self) -> str:
        parts = [f"{r}: {len(v)} (e.g. {', '.join(sorted(v)[:3])})" for r, v in sorted(self.violations.items()) if v]
        return "matching gate refused the bake — " + "; ".join(parts)


def check_admin_units(
    units: Iterable[tuple[str, str]],
    official: Mapping[str, tuple[str, str]],
    previous: Mapping[str, str] | None = None,
) -> GateReport:
    """(administrative_unit_id, canonical_code) of the served layer against the official code list.

    - every code exists in the official list;
    - no id and no code is served twice;
    - every existing sido has at least one unit;
    - no id served before is missing now (renumbering carries ids, so a vanished id is a lost place).
    """

    report = GateReport()
    ids: collections.Counter[str] = collections.Counter()
    codes: collections.Counter[str] = collections.Counter()
    served_sidos = set()
    for unit_id, code in units:
        report.checked += 1
        ids[unit_id] += 1
        codes[code] += 1
        served_sidos.add(code[:2])
        if official.get(code, ("", ""))[1] != EXISTS:
            report.refuse("code not existing in the official list", code)
    for unit_id, n in ids.items():
        if n > 1:
            report.refuse("id served twice", unit_id)
    for code, n in codes.items():
        if n > 1:
            report.refuse("code served twice", code)
    sidos = {c[:2] for c, (_, s) in official.items() if s == EXISTS and c.endswith("00000000")}
    for sido in sorted(sidos - served_sidos):
        report.refuse("existing sido with no unit", sido)
    if previous:
        vanished = set(previous) - set(ids)
        if len(vanished) > MAX_VANISHED_ADMIN_IDS:
            for unit_id in vanished:
                report.refuse("id served before is gone", f"{unit_id}({previous[unit_id]})")
    return report

