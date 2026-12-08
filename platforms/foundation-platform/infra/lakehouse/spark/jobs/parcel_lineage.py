"""Parcel lineage kernels (root ADR-0113): which old parcel became which new parcel, and on what evidence.

Everything here is pure Python over plain values so the lane that runs `infra/lakehouse/spark/tests`
(no PySpark) exercises every rule. The scheduled derivation runs in DuckDB inside the publisher
(`foundation-publisher-silver/src/parcel_lineage_stage/derive.sql`, root ADR-0559): the rules it applies
(the 동 pairs, lots carried under a paired 동, the history texts, area and category) are written there, and
`tests/test_parcel_lineage_duckdb_fixture.py` holds these kernels and that SQL to one fixture. The
building-register, ownership and lot-order rules are only here: no scheduled run has fed them.

Evidence is codes and official records only. Polygon overlap or containment is never evidence
(ADR-0113 §4): a pair that only the geometry would suggest stays `pending`.
"""

from __future__ import annotations

import collections
import json
import re
from dataclasses import dataclass, field
from pathlib import Path
from typing import Callable, Iterable, Mapping, Sequence

import legal_dong_code_change_views as views

RULES_VERSION = "parcel-lineage.v1"

# Grades, strongest first (ADR-0113 §4). The effective link of an old parcel is its highest grade.
GRADES = ("official", "code_derived", "evidence_strong", "evidence_weak", "needs_review", "pending")
GRADE_RANK = {grade: rank for rank, grade in enumerate(GRADES)}
RELATIONS = (
    "code_change",
    "jurisdiction_transfer",
    "registration_conversion",
    "merge",
    "split",
    "resurvey",
    "other",
)
# A dong whose lots survive under its new code below this share has been split, not renamed
# (ADR-0113 §5); only its vanished lots go on to the evidence rules. The 법정동 change pairing uses the
# same line to pair a dong by its 지번 set (ADR-0144), so the value lives in its contract.
SPLIT_SIGNAL_OVERLAP = float(
    json.loads(
        (Path(__file__).resolve().parents[2] / "contracts" / "code-go-kr-legal-dong.contract.json").read_text(encoding="utf-8")
    )["pairing"]["jibun_overlap_min_share"]
)
EXISTS, ABOLISHED = "존재", "폐지"
PNU_PATTERN = re.compile(r"[0-9]{19}")
LOT_PATTERN = re.compile(r"(산\s*)?([0-9]{1,4})(?:-([0-9]{1,4}))?")


@dataclass(frozen=True)
class Link:
    predecessor_pnu: str
    successor_pnu: str
    relation: str
    grade: str
    evidence_kind: str
    evidence_ref: str = ""
    effective_date: str = ""


@dataclass
class DongPairing:
    """Old legal dong -> new legal dong for one snapshot pair, with the change table's evidence for each."""

    pairs: dict[str, str] = field(default_factory=dict)
    how: dict[str, str] = field(default_factory=dict)
    lot_overlap: dict[str, float] = field(default_factory=dict)
    unpaired: list[str] = field(default_factory=list)
    # Codes that held lots before and none after while the table records no pair for them in the
    # window: the change table is behind, and carrying on would link none of their lots by code.
    unrecorded: list[str] = field(default_factory=list)

    def to_new(self, pnu: str) -> str:
        return self.pairs.get(pnu[:10], pnu[:10]) + pnu[10:]

    def to_old(self, pnu: str) -> str:
        """The number the same lot had at the earlier snapshot, when its dong was renamed."""

        reverse = getattr(self, "_reverse", None)
        if reverse is None:
            reverse = {new: old for old, new in self.pairs.items() if new != old}
            self._reverse = reverse
        return reverse.get(pnu[:10], pnu[:10]) + pnu[10:]

    def split_signals(self) -> list[str]:
        return sorted(c for c, share in self.lot_overlap.items() if share < SPLIT_SIGNAL_OVERLAP)


# --- the official code list ------------------------------------------------------------------


def parse_code_list(text: str) -> dict[str, tuple[str, str]]:
    """The 행정표준코드 법정동코드 전체자료 (code<TAB>full name<TAB>존재|폐지) as {code: (name, status)}.

    The file carries no dates and no successor codes; everything about change comes from comparing
    two of these snapshots. A malformed row is refused rather than skipped: a silently dropped code
    later reads as an abolished one.
    """
    rows: dict[str, tuple[str, str]] = {}
    lines = [line for line in text.splitlines() if line.strip()]
    if not lines or not lines[0].startswith("법정동코드"):
        raise ValueError("not a 법정동코드 전체자료 file: the header row is missing")
    for number, line in enumerate(lines[1:], start=2):
        parts = line.split("\t")
        if len(parts) != 3:
            raise ValueError(f"line {number}: expected code, name, status; got {len(parts)} fields")
        code, name, status = (part.strip() for part in parts)
        if not re.fullmatch(r"[0-9]{10}", code):
            raise ValueError(f"line {number}: {code!r} is not a 10-digit 법정동코드")
        if status not in (EXISTS, ABOLISHED):
            raise ValueError(f"line {number}: status {status!r} is neither {EXISTS} nor {ABOLISHED}")
        if code in rows:
            raise ValueError(f"line {number}: {code} appears twice")
        rows[code] = (name, status)
    return rows


OFFICIAL_PARCEL_HISTORY = "official:parcel-history"
SAME_LOT_UNRECORDED_DONG = "same_lot_unrecorded_dong"


def late_official_pairs(changes: Iterable[Mapping[str, object]], codes: set[str], from_date: str) -> dict[str, str]:
    """{old: new} for the `codes` the official parcel history renumbered to one new code before
    `from_date`: the provider kept their lots under the old number after the change took effect
    (root ADR-0145 §2's 2026-12-08 addendum; 2026-11: 4119010100, renumbered 2024-01-01)."""

    before = from_date.replace("-", "")
    found: dict[str, set[str]] = {}
    for pair in views.pair_rows(changes):
        day = pair["effective_date"].replace("-", "")
        if (pair["level"] in views.LEAF_LEVELS and pair["old_code"] != pair["new_code"] and pair["old_code"] in codes
                and pair["source"] == OFFICIAL_PARCEL_HISTORY and day and day < before):
            found.setdefault(pair["old_code"], set()).add(pair["new_code"])
    return {old: next(iter(news)) for old, news in sorted(found.items()) if len(news) == 1}


def dong_pairing_from_changes(
    changes: Iterable[Mapping[str, object]],
    lots_before: Mapping[str, set[str]],
    lots_after: Mapping[str, set[str]],
    from_date: str | None = None,
    to_date: str | None = None,
) -> DongPairing:
    """Old 동·리 -> new 동·리, read from the code change table (root ADR-0145 §2).

    The lineage does not pair codes itself: `changes` are rows of `silver.legal_dong_code_change`
    (`legal_dong_code_change_views.leaf_pairs`), only those effective from `from_date` to `to_date`
    with both days included: a code renumbered after the later snapshot still holds its lots there.
    A code the table does not move keeps its number, so it is not listed. An old code the table
    sends to two new codes was split and is `unpaired`: its lots go on to the evidence rules one by
    one. A code that held lots before and none after while the table records no pair for it is
    `unpaired` and `unrecorded`, whose lots the caller quarantines, unless the official parcel history
    renumbered it before the window: then its one official pair carries them (root ADR-0145 §2's
    2026-12-08 addendum). Lot overlap is recorded for every pair so a split the table missed shows up
    as a low share.
    """

    changes = list(changes)
    pairing = DongPairing()
    for old, news in sorted(views.leaf_pairs(changes, from_date, to_date).items()):
        if len(news) != 1:
            pairing.unpaired.append(old)
            continue
        (new, source), = news.items()
        pairing.pairs[old], pairing.how[old] = new, source
    lingering = sorted(
        code for code in lots_before if code not in lots_after and code not in pairing.pairs and code not in pairing.unpaired
    )
    late = late_official_pairs(changes, set(lingering), from_date) if from_date else {}
    for old, new in late.items():
        pairing.pairs[old], pairing.how[old] = new, OFFICIAL_PARCEL_HISTORY
    pairing.unrecorded = [code for code in lingering if code not in late]
    pairing.unpaired = sorted(pairing.unpaired + pairing.unrecorded)
    for c, n in pairing.pairs.items():
        before = lots_before.get(c, set())
        if before:
            pairing.lot_overlap[c] = len(before & lots_after.get(n, set())) / len(before)
    return pairing


# --- parcels that kept their lot number -------------------------------------------------------


def lot(pnu: str) -> str:
    """Everything after the legal dong: ledger kind + main + sub number."""

    return pnu[10:]


def lots_by_dong(pnus: Iterable[str]) -> dict[str, set[str]]:
    out: dict[str, set[str]] = collections.defaultdict(set)
    for p in pnus:
        out[p[:10]].add(lot(p))
    return out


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


def carry_over(before: set[str], after: set[str], pairing: DongPairing) -> tuple[list[Link], set[str], set[str]]:
    """Links for parcels whose lot survives under the paired dong; returns (links, vanished, appeared).

    A parcel whose dong code did not change is not a lineage event and gets no row: the lineage
    records changes, the registry records presence.
    """

    links: list[Link] = []
    kept: set[str] = set()
    reached: set[str] = set()
    for p in before:
        q = pairing.to_new(p)
        if q in after:
            kept.add(p)
            reached.add(q)
            if q != p:
                links.append(Link(p, q, "code_change", "code_derived", SAME_LOT_PAIRED_DONG, pairing.how.get(p[:10], "")))
    return links, before - kept, after - reached


# --- the land movement history ----------------------------------------------------------------


@dataclass(frozen=True)
class MovementEvent:
    pnu: str
    reason_code: str
    reason: str
    moved_at: str
    erased_at: str
    land_category_code: str = ""
    area_m2: str = ""


def lot_ref_to_pnu(dong: str, ref: str) -> str | None:
    """`산 27-1` / `454-30` / `111` inside a history text, in the dong the text belongs to."""

    m = LOT_PATTERN.fullmatch(ref.strip())
    if not m:
        return None
    ledger = "2" if m.group(1) else "1"
    return f"{dong}{ledger}{int(m.group(2)):04d}{int(m.group(3) or 0):04d}"


MERGED_AWAY = re.compile(r"^(산\s*[0-9]+(?:-[0-9]+)?|[0-9]+(?:-[0-9]+)?)\s*번과\s*합병되어\s*말소")
SPLIT_FROM = re.compile(r"^(산\s*[0-9]+(?:-[0-9]+)?|[0-9]+(?:-[0-9]+)?)\s*번에서\s*분할")
CONVERTED_FROM = re.compile(r"^(산\s*[0-9]+(?:-[0-9]+)?)\s*번에서\s*등록전환")
JURISDICTION_TRANSFER_CODE = "52"


def history_links(
    events: Iterable[MovementEvent],
    since: str,
    until: str,
    pairing: DongPairing | None = None,
) -> list[Link]:
    """Official links the history text states, for events dated in [since, until).

    "62번과 합병되어 말소" on a closed parcel names the lot it merged into; "454-30번에서 분할" on a
    new parcel names its parent; "산 27-1번에서 등록전환" names the mountain-ledger lot it came
    from. The referenced lot is in the same legal dong, so the text is enough to build its PNU.

    `since` is the earlier snapshot's date: an event before it is already in that snapshot and
    would be counted twice. The history is written under the codes of its own time, so with a
    `pairing` each end is written the way the snapshot it belongs to spells it — a predecessor as
    the earlier snapshot's number, a successor as the later one's.
    """

    # One spelling per end, whether or not that parcel happens to be in the snapshot: a lot that was
    # created and closed between the two snapshots is written in the same code system as the rest,
    # so the same event reported under the old and the new code collapses to one link.
    def as_before(pnu: str) -> str:
        return pairing.to_old(pnu) if pairing is not None else pnu

    def as_after(pnu: str) -> str:
        return pairing.to_new(pnu) if pairing is not None else pnu

    links: list[Link] = []
    for e in events:
        if not (since <= e.moved_at < until):
            continue
        dong = e.pnu[:10]
        text = e.reason.strip()
        if m := MERGED_AWAY.match(text):
            target = lot_ref_to_pnu(dong, m.group(1))
            if target and target != e.pnu:
                links.append(Link(as_before(e.pnu), as_after(target), "merge", "official", "history_text", text, e.moved_at))
        elif m := SPLIT_FROM.match(text):
            parent = lot_ref_to_pnu(dong, m.group(1))
            if parent and parent != e.pnu:
                links.append(Link(as_before(parent), as_after(e.pnu), "split", "official", "history_text", text, e.moved_at))
        elif m := CONVERTED_FROM.match(text):
            source = lot_ref_to_pnu(dong, m.group(1))
            if source and source != e.pnu:
                links.append(
                    Link(as_before(source), as_after(e.pnu), "registration_conversion", "official", "history_text", text, e.moved_at)
                )
    return sorted(set(links), key=lambda link: (link.predecessor_pnu, link.successor_pnu, link.relation))


def unexplained(vanished: set[str], links: Sequence[Link]) -> set[str]:
    """Vanished parcels no official or code-derived link accounts for: the attribute-evidence pool."""

    explained = {link.predecessor_pnu for link in links if GRADE_RANK[link.grade] <= GRADE_RANK["code_derived"]}
    return vanished - explained


def partition_valid(pnus: Iterable[str]) -> tuple[set[str], set[str]]:
    """(well-formed 19-digit PNUs, malformed source values) — a malformed value is reported, not paired."""

    good, bad = set(), set()
    for p in pnus:
        (good if PNU_PATTERN.fullmatch(p) else bad).add(p)
    return good, bad


def transferred_in(events: Iterable[MovementEvent], since: str, until: str) -> set[str]:
    """New parcels the history marks as moved in by a jurisdiction change (사유 52) in the window."""

    return {e.pnu for e in events if e.reason_code == JURISDICTION_TRANSFER_CODE and since <= e.moved_at < until}


# --- building register continuity -------------------------------------------------------------


def building_links(before: Mapping[str, str], after: Mapping[str, str], vanished: set[str], appeared: set[str]) -> list[Link]:
    """A building keeps its register key while its lot is renumbered: key -> (old PNU, new PNU).

    Only links a vanished parcel to an appeared one, and only when every building on the old
    parcel points at the same new parcel — two buildings disagreeing means the pair is not known.
    """

    targets: dict[str, set[str]] = collections.defaultdict(set)
    for key, old in before.items():
        new = after.get(key)
        if new and old in vanished and new in appeared:
            targets[old].add(new)
    return [
        Link(old, next(iter(news)), "jurisdiction_transfer", "code_derived", "building_register_key")
        for old, news in sorted(targets.items())
        if len(news) == 1
    ]


# --- attribute evidence -----------------------------------------------------------------------


@dataclass(frozen=True)
class ParcelFacts:
    area_m2: str
    land_category_code: str
    owner_kind: str | None = None
    co_owner_count: str | None = None


def _area(value: str) -> str:
    try:
        return f"{float(value):.1f}"
    except (TypeError, ValueError):
        return ""


def attribute_links(old: Mapping[str, ParcelFacts], new: Mapping[str, ParcelFacts], relation: str) -> list[Link]:
    """Pairs whose official attributes single each other out (ADR-0113 §4).

    evidence_strong: area, category, owner kind and co-owner count all equal, unique on both sides.
    evidence_weak:   area and category unique on both sides, ownership unknown on the old side, or
                     ownership was what broke an area+category tie.
    needs_review:    area and category unique on both sides but ownership differs.
    A new parcel matched by none of these gets a pending row, so it is listed, not forgotten.
    """

    def base(f: ParcelFacts) -> tuple[str, str]:
        return (_area(f.area_m2), f.land_category_code)

    def owner(f: ParcelFacts) -> tuple[str, str] | None:
        if f.owner_kind is None:
            return None
        return (f.owner_kind, (f.co_owner_count or "0").lstrip("0") or "0")

    by_old: dict[tuple[str, str], list[str]] = collections.defaultdict(list)
    by_new: dict[tuple[str, str], list[str]] = collections.defaultdict(list)
    for p, f in old.items():
        if base(f)[0]:
            by_old[base(f)].append(p)
    for p, f in new.items():
        if base(f)[0]:
            by_new[base(f)].append(p)
    links: list[Link] = []
    paired: set[str] = set()
    for key, news in by_new.items():
        olds = by_old.get(key, [])
        if len(news) == 1 and len(olds) == 1:
            n, o = news[0], olds[0]
            on, oo = owner(new[n]), owner(old[o])
            if oo is None or on is None:
                grade, kind = "evidence_weak", "area+category"
            elif on == oo:
                grade, kind = "evidence_strong", "area+category+ownership"
            else:
                grade, kind = "needs_review", "area+category, ownership differs"
            links.append(Link(o, n, relation, grade, kind))
            paired.add(n)
            continue
        for n in news:
            on = owner(new[n])
            if on is None:
                continue
            rivals = [m for m in news if owner(new[m]) == on]
            cands = [o for o in olds if owner(old[o]) == on]
            if len(rivals) == 1 and len(cands) == 1:
                links.append(Link(cands[0], n, relation, "evidence_weak", "area+category, ownership tie-break"))
                paired.add(n)
    for n in sorted(set(new) - paired):
        links.append(Link("", n, relation, "pending", "no unique attribute match"))
    return links


def lot_key(pnu: str) -> tuple[str, str, int, int]:
    """Order of lots inside a dong: ledger kind, main number, sub number."""

    return (pnu[:10], pnu[10], int(pnu[11:15]), int(pnu[15:19]))


def lot_order_links(
    anchors: Mapping[str, str],
    unmatched_new: Iterable[str],
    unmatched_old: Iterable[str],
    new_facts: Mapping[str, ParcelFacts],
    old_facts: Mapping[str, ParcelFacts],
    relation: str,
) -> list[Link]:
    """Pair re-lotted parcels by their place between anchored neighbours (ADR-0113 §4).

    When land is transferred and re-lotted, the new lots are issued in the order of the old ones.
    `anchors` (new -> old, code_derived or evidence_strong) fix points of that order. The rule is
    used for a (new dong, old dong) pair only if the anchors never invert the order; then, inside
    each gap between consecutive anchors:
      - equal counts on both sides whose area and category agree pairwise in order -> all pair;
      - otherwise a new parcel pairs with the one old parcel of the gap sharing its (area, category),
        when that pair of values occurs exactly once on each side.
    Everything paired is area- and category-equal and bounded by official neighbours.
    """

    def facts_key(f: ParcelFacts | None) -> tuple[str, str] | None:
        if f is None or not _area(f.area_m2):
            return None
        return (_area(f.area_m2), f.land_category_code)

    groups: dict[tuple[str, str], list[tuple[str, str]]] = collections.defaultdict(list)
    for new, old in anchors.items():
        groups[(new[:10], old[:10])].append((new, old))
    news_by_dong: dict[str, list[str]] = collections.defaultdict(list)
    for p in unmatched_new:
        news_by_dong[p[:10]].append(p)
    olds_by_dong: dict[str, list[str]] = collections.defaultdict(list)
    for p in unmatched_old:
        olds_by_dong[p[:10]].append(p)
    old_dongs_of_new = collections.defaultdict(set)
    for new_dong, old_dong in groups:
        old_dongs_of_new[new_dong].add(old_dong)

    links: list[Link] = []
    for (new_dong, old_dong), pairs in sorted(groups.items()):
        if len(old_dongs_of_new[new_dong]) != 1:
            continue  # two source dongs feed this dong: position alone cannot say which
        pairs.sort(key=lambda item: lot_key(item[0]))
        olds_in_order = [lot_key(o) for _, o in pairs]
        if any(b < a for a, b in zip(olds_in_order, olds_in_order[1:])):
            continue  # the anchors do not keep the order: the premise fails here
        bounds: list[tuple[str | None, str | None]] = [(None, None), *pairs, (None, None)]
        news = sorted(news_by_dong.get(new_dong, []), key=lot_key)
        olds = sorted(olds_by_dong.get(old_dong, []), key=lot_key)
        for (n0, o0), (n1, o1) in zip(bounds, bounds[1:]):
            gap_new = [p for p in news if (n0 is None or lot_key(p) > lot_key(n0)) and (n1 is None or lot_key(p) < lot_key(n1))]
            gap_old = [p for p in olds if (o0 is None or lot_key(p) > lot_key(o0)) and (o1 is None or lot_key(p) < lot_key(o1))]
            if not gap_new or not gap_old:
                continue
            if len(gap_new) == len(gap_old) and all(
                facts_key(new_facts.get(n)) is not None and facts_key(new_facts.get(n)) == facts_key(old_facts.get(o))
                for n, o in zip(gap_new, gap_old)
            ):
                chosen = list(zip(gap_new, gap_old))
            else:
                new_by_key: dict[tuple[str, str], list[str]] = collections.defaultdict(list)
                old_by_key: dict[tuple[str, str], list[str]] = collections.defaultdict(list)
                for n in gap_new:
                    if (k := facts_key(new_facts.get(n))) is not None:
                        new_by_key[k].append(n)
                for o in gap_old:
                    if (k := facts_key(old_facts.get(o))) is not None:
                        old_by_key[k].append(o)
                chosen = sorted(
                    (new_by_key[k][0], old_by_key[k][0])
                    for k in new_by_key
                    if len(new_by_key[k]) == 1 and len(old_by_key.get(k, [])) == 1
                )
                matched_old = [lot_key(o) for _, o in sorted(chosen, key=lambda item: lot_key(item[0]))]
                if any(b < a for a, b in zip(matched_old, matched_old[1:])):
                    chosen = []  # the unique matches themselves would invert the order: take none
            links.extend(Link(o, n, relation, "evidence_strong", "lot order+area+category") for n, o in chosen)
    return links


# --- effective link and reconciliation ------------------------------------------------------------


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


@dataclass
class Reconciliation:
    before: int
    after: int
    kept: int
    vanished: int
    appeared: int
    vanished_explained: int
    appeared_explained: int

    @property
    def balanced(self) -> bool:
        return self.before - self.vanished + self.appeared == self.after

    def as_dict(self) -> dict[str, int | bool]:
        return {**self.__dict__, "balanced": self.balanced}


def reconcile(before: set[str], after: set[str], vanished: set[str], appeared: set[str], links: Sequence[Link]) -> Reconciliation:
    """`before − vanished + appeared = after`, and how many of the changes a non-pending link explains."""

    explained_old = {link.predecessor_pnu for link in links if link.grade != "pending" and link.predecessor_pnu}
    explained_new = {link.successor_pnu for link in links if link.grade != "pending"}
    return Reconciliation(
        before=len(before),
        after=len(after),
        kept=len(before) - len(vanished),
        vanished=len(vanished),
        appeared=len(appeared),
        vanished_explained=len(vanished & explained_old),
        appeared_explained=len(appeared & explained_new),
    )


def cardinality(links: Sequence[Link]) -> dict[tuple[str, str], str]:
    """1:1, 1:N, N:1 or N:M for each (predecessor, successor) among the non-pending links."""

    real = [link for link in links if link.grade != "pending" and link.predecessor_pnu]
    outs = collections.Counter(link.predecessor_pnu for link in real)
    ins = collections.Counter(link.successor_pnu for link in real)
    result = {}
    for link in real:
        many_out, many_in = outs[link.predecessor_pnu] > 1, ins[link.successor_pnu] > 1
        result[(link.predecessor_pnu, link.successor_pnu)] = {
            (False, False): "1:1",
            (True, False): "1:N",
            (False, True): "N:1",
            (True, True): "N:M",
        }[(many_out, many_in)]
    return result


def valid_pnu(pnu: str) -> bool:
    return bool(PNU_PATTERN.fullmatch(pnu))


# --- what the readers of the lineage share ----------------------------------------------------

IDENTIFIER = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")
SNAPSHOT_ID = re.compile(r"^[A-Za-z0-9._:-]{1,200}$")
PREFIX = re.compile(r"^[0-9]{2}$")
DATE = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$")


def sql_prefixes(csv: str) -> str:
    return ", ".join(f"'{p}'" for p in csv.split(","))


# --- one derivation ---------------------------------------------------------------------------


def quarantine_links(
    unrecorded: Sequence[str], vanished: set[str], appeared: set[str], explained: Sequence[Link]
) -> tuple[list[Link], list[str]]:
    """The lots of the `unrecorded` codes no other link explains, quarantined one by one instead of
    refusing the derivation (root ADR-0145 §2's 2026-12-08 addendum): a lot whose one candidate is the
    parcel that appeared with the same lot number in the same 시군구 is a `needs_review` link the
    steward queue shows; the others are returned by number, for the run to name."""

    codes = set(unrecorded)
    linked = {link.predecessor_pnu for link in explained}
    reached = {link.successor_pnu for link in explained if link.grade != "pending"}
    free = sorted(p for p in appeared if p not in reached)
    links: list[Link] = []
    without: list[str] = []
    for pnu in sorted(p for p in vanished if p[:10] in codes and p not in linked):
        candidates = [q for q in free if q[:5] == pnu[:5] and q[10:] == pnu[10:]]
        if len(candidates) == 1:
            links.append(Link(pnu, candidates[0], "code_change", "needs_review", SAME_LOT_UNRECORDED_DONG, ""))
        else:
            without.append(pnu)
    return links, without


def derive(
    before_raw: set[str],
    after_raw: set[str],
    changes: list[dict[str, object]],
    events: set[MovementEvent],
    from_date: str,
    to_date: str,
    facts_before: Callable[[set[str]], Iterable[MovementEvent]],
    buildings_before: dict[str, str],
    buildings_after: dict[str, str],
    ownership_old: dict[str, dict[str, object]],
    facts_new: dict[str, dict[str, object]],
) -> tuple[list[Link], dict[str, object]]:
    """Every rule of ADR-0113 §4·§5 in order; returns the links and the summary facts.

    `events` are the window's events the rules read (merge, split, conversion text and jurisdiction
    transfers); `facts_before(pnus)` returns the latest pre-window events of the parcels the attribute
    rule needs, so the whole history never has to be held at once.
    """

    before, bad_before = partition_valid(before_raw)
    after, bad_after = partition_valid(after_raw)
    lots_before, lots_after = lots_by_dong(before), lots_by_dong(after)
    pairing = dong_pairing_from_changes(changes, lots_before, lots_after, from_date, to_date)
    code_links, vanished, appeared = carry_over(before, after, pairing)
    history = history_links(events, from_date, to_date, pairing)
    moved_in = transferred_in(events, from_date, to_date) & appeared
    building = building_links(
        {k: pairing.to_old(p) for k, p in buildings_before.items()},
        {k: pairing.to_new(p) for k, p in buildings_after.items()},
        vanished,
        appeared,
    )
    pool = unexplained(vanished, history + building)
    latest: dict[str, MovementEvent] = {}
    for e in facts_before(pool):
        q = pairing.to_old(e.pnu)
        if q in pool and e.moved_at < from_date and (q not in latest or e.moved_at >= latest[q].moved_at):
            latest[q] = e
    old_facts = {
        p: ParcelFacts(
            str(e.area_m2),
            e.land_category_code,
            (ownership_old.get(p) or {}).get("owner_kind"),
            (ownership_old.get(p) or {}).get("co_owner_count"),
        )
        for p, e in latest.items()
    }
    new_latest: dict[str, MovementEvent] = {}
    for e in events:
        if e.pnu in moved_in and (e.pnu not in new_latest or e.moved_at >= new_latest[e.pnu].moved_at):
            new_latest[e.pnu] = e
    new_facts = {}
    for p in moved_in:
        f = facts_new.get(p) or {}
        e = new_latest.get(p)
        new_facts[p] = ParcelFacts(
            str(f.get("area_m2", e.area_m2 if e else "")),
            str(f.get("land_category_code", e.land_category_code if e else "")),
            f.get("owner_kind"),
            f.get("co_owner_count"),
        )
    already = {link.successor_pnu for link in building}
    attribute = attribute_links(old_facts, {p: v for p, v in new_facts.items() if p not in already}, "jurisdiction_transfer")
    anchors = {
        link.successor_pnu: link.predecessor_pnu
        for link in building + attribute
        if link.predecessor_pnu and link.grade in ("code_derived", "evidence_strong")
    }
    ordered = lot_order_links(
        anchors,
        [p for p in moved_in if p not in anchors],
        [p for p in old_facts if p not in set(anchors.values())],
        new_facts,
        old_facts,
        "jurisdiction_transfer",
    )
    explained = history + building + attribute + ordered
    quarantine, without_candidate = quarantine_links(pairing.unrecorded, vanished, appeared, explained)
    links = code_links + explained + quarantine
    best, conflicts = effective_links(links)
    rec = reconcile(before, after, vanished, appeared, links)
    summary = {
        "reconciliation": rec.as_dict(),
        "malformed_source_pnus": {"before": sorted(bad_before)[:20], "after": sorted(bad_after)[:20], "count": len(bad_before) + len(bad_after)},
        "dongs": {"paired": len(pairing.pairs), "how": dict(collections.Counter(pairing.how.values())), "unpaired": pairing.unpaired},
        "split_signals": {c: round(pairing.lot_overlap[c], 4) for c in pairing.split_signals()},
        "links_by_relation": dict(collections.Counter(link.relation for link in links)),
        "links_by_grade": dict(collections.Counter(link.grade for link in links)),
        "transferred_in": len(moved_in),
        "effective_grade_of_transferred_in": dict(collections.Counter(best[p].grade if p in best else "none" for p in moved_in)),
        "identity_conflicts": [
            {"successor": a.successor_pnu, "kept": [a.predecessor_pnu, a.grade], "other": [b.predecessor_pnu, b.grade]} for a, b in conflicts[:50]
        ],
        "identity_conflict_count": len(conflicts),
        "quarantined": {
            "codes": pairing.unrecorded,
            "lots": len(quarantine) + len(without_candidate),
            "without_candidate": without_candidate,
        },
    }
    return links, summary
