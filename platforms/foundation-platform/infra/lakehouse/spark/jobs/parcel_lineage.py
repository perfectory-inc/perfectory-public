"""What the readers of the parcel lineage share (root ADR-0113): its grades, its link and the rules over them.

The derivation runs in DuckDB inside the publisher (`foundation-publisher-silver/src/parcel_lineage_stage`,
root ADR-0559, rules v3 of root ADR-0645 §3); the v1/v2 derive kernels this module held were removed before
launch (W134d). What stays is what other jobs import: the grade order, the link, the identity relations, the
legal-dong pairing's overlap line, the PNU shape and the 동 pair rule over lineage rows.

Pure Python over plain values, so the lane that runs `infra/lakehouse/spark/tests` (no PySpark) exercises it.
"""

from __future__ import annotations

import json
import re
from dataclasses import dataclass
from pathlib import Path
from typing import Iterable, Mapping, Sequence

import legal_dong_code_change_views as views
import platform_contracts

# Grades, strongest first (ADR-0113 §4). The effective link of an old parcel is its highest grade.
GRADES = ("official", "inferred", "code_derived", "evidence_strong", "evidence_weak", "needs_review", "pending")
GRADE_RANK = {grade: rank for rank, grade in enumerate(GRADES)}
# A dong whose lots survive under its new code below this share has been split, not renamed
# (ADR-0113 §5); only its vanished lots go on to the evidence rules. The 법정동 change pairing uses the
# same line to pair a dong by its 지번 set (ADR-0144), so the value lives in its contract.
SPLIT_SIGNAL_OVERLAP = float(
    json.loads(
        (Path(__file__).resolve().parents[2] / "contracts" / "code-go-kr-legal-dong.contract.json").read_text(encoding="utf-8")
    )["pairing"]["jibun_overlap_min_share"]
)
PNU_PATTERN = re.compile(platform_contracts.pnu_pattern())


@dataclass(frozen=True)
class Link:
    predecessor_pnu: str
    successor_pnu: str
    relation: str
    grade: str
    evidence_kind: str
    evidence_ref: str = ""
    effective_date: str = ""


def lot(pnu: str) -> str:
    """Everything after the legal dong: ledger kind + main + sub number."""

    return pnu[10:]


# The evidence kind of a code_change link carried by a 동 pair; its `evidence_ref` is the pair's source.
SAME_LOT_PAIRED_DONG = "same_lot_paired_dong"


def drop_outranked_code_changes(rows: Iterable[Mapping[str, object]]) -> list[Mapping[str, object]]:
    """The lineage rows without the code_change links a better-graded 동 pair replaced (root ADR-0329 §3).

    A parcel renumbered with its 동 has one successor. When a derived 동 pair was later superseded by
    official evidence, the re-derivation appends the link the official pair carries next to the one
    the withdrawn pair carried (the lineage is append-only): of one predecessor's `same_lot_paired_dong`
    links, only those whose pair source has the best grade (`views.evidence_rank`) stand. Every other
    row passes unchanged; `parcel_lineage_section.drop_outranked_code_changes_frame` is the same rule
    over a frame.
    """

    rows = list(rows)

    def ranked(row: Mapping[str, object]) -> bool:
        return row.get("evidence_kind") == SAME_LOT_PAIRED_DONG and bool(row.get("predecessor_pnu"))

    best: dict[object, int] = {}
    for row in rows:
        if ranked(row):
            rank = views.evidence_rank(str(row.get("evidence_ref") or ""))
            best[row["predecessor_pnu"]] = min(rank, best.get(row["predecessor_pnu"], rank))
    return [row for row in rows
            if not ranked(row) or views.evidence_rank(str(row.get("evidence_ref") or "")) == best[row["predecessor_pnu"]]]


# Relations that claim "the same land under another number": a successor has exactly one such
# predecessor. Merges and splits legitimately give a parcel several predecessors or successors.
IDENTITY_RELATIONS = frozenset({"code_change", "jurisdiction_transfer", "registration_conversion"})


def effective_links(links: Sequence[Link]) -> tuple[dict[str, Link], list[tuple[Link, Link]]]:
    """The highest-grade link per successor, and every identity claim that disagrees with a stronger one.

    Two links disagree when both claim the successor is the same land as a different predecessor.
    A merge naming a second predecessor is not a disagreement.
    """

    best: dict[str, Link] = {}
    identity: dict[str, Link] = {}
    conflicts: list[tuple[Link, Link]] = []
    for link in sorted(links, key=lambda item: GRADE_RANK[item.grade]):
        best.setdefault(link.successor_pnu, link)
        if link.relation not in IDENTITY_RELATIONS or not link.predecessor_pnu:
            continue
        stronger = identity.get(link.successor_pnu)
        if stronger is None:
            identity[link.successor_pnu] = link
        elif stronger.predecessor_pnu != link.predecessor_pnu:
            conflicts.append((stronger, link))
    return best, conflicts


# --- what the readers of the lineage share ----------------------------------------------------

IDENTIFIER = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")
PREFIX = re.compile(r"^[0-9]{2}$")
