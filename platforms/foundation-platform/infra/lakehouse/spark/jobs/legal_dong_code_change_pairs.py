#!/usr/bin/env python3
"""Pair 법정동 code changes into the one record of them, and project the 시군구 crosswalk the hub
loaders read (root ADR-0143, ADR-0144, ADR-0145).

No Spark (root ADR-0559): the rules here are plain Python, and the lakehouse is read and written by
the publisher's DuckDB, which exchanges files with this module in the run's work folder (`--inputs`):

    publisher export-legal-dong-pairing-inputs   (tables)   snapshot.json, recorded.json, official-links.txt
    legal_dong_code_change_pairs.py parcel-requests          parcel-requests.json: the editions and 동 to read
    publisher export-legal-dong-pairing-inputs   (parcels)  parcels.json and one parcels-N.jsonl per request
    legal_dong_code_change_pairs.py ... --inputs DIR         the plan: append.jsonl (the rows) and plan.json
    publisher append-legal-dong-code-changes                 appends them; held.json, appended.json
    legal_dong_code_change_pairs.py ... --emit-appended      the projection, the steward list, the summary

One run reads one code.go.kr full-table snapshot (`silver.legal_dong_code`, loaded by
`load-legal-dong-code-snapshot`) and the changes already recorded
(`silver.legal_dong_code_change`), optionally two parcel snapshots, then:

1. pairs every change the code table holds, of every year, from data only
   (`code_go_kr_legal_dong.pair_changes`): what the change table already records, the date + name
   rule, the 지번 sets of the parcel editions that bracket each change (`--jibun-evidence
   editions`: per abolished 동, the latest edition the source contract holds extracted before its
   abolition and the earliest after, read from `silver.parcel_boundary`; a code whose editions
   the contract does not hold, or the table does not, waits for them by name), and a roll-up of
   동 pairs to the 시군구 and 시도 above them. The official parcel-number history (필지고유번호변동연혁,
   VWorld 30527) is read from `silver.parcel_number_change_history` (`--official-history-table`): the
   links of every date, decided before the 지번 step (root ADR-0150). Off
   without the option, and what only it could settle is reported `awaiting_data` (ADR-0144 §4).
   The parcel lineage is not evidence here: it reads its 동 pairs from this table (ADR-0145 §2);
2. appends the changes not yet recorded to `silver.legal_dong_code_change`, the only table it
   writes: the pairs, and a `supersession` row for each recorded inference that official evidence of
   the same change contradicts (root ADR-0329; the views then read the official pair in its place);
3. writes the crosswalk projection (`--projection-output`) the hub exports read: a view of the
   change table (`legal_dong_code_change_views.sigungu_crosswalk_view`) naming the change table
   snapshot it was read at, and the steward list (`--review-output`).

The 코드변경안내 notice board is not a source (ADR-0144).

`--validate-only` does all of it and writes nothing to the lakehouse, only the output files. With
`--table-html` it reads a local full-table file (and `--edition-pnus` files for the parcel table);
with `--inputs` it reads the lakehouse as a scheduled run does (the snapshot, the recorded changes and
the parcel editions, as the publisher exported them) — the real-data check (its host wrapper left
with the host, W136).

The steward list reaches the people who decide it through the steward API (root ADR-0263): the run
writes it as a review handoff (`--review-handoff-output`, unit `legal_dong`) that
`load-lineage-review-items` loads into the steward database, and a steward approves or refuses each
pair on the Dawneer screen. The standing approvals come back as `export-legal-dong-steward-decisions`
writes them (`--steward-decision-export`); the run checks each again against the table and its own
steward list, appends it as `steward:<who>` rows and pairs with it, and names the decisions it
recorded (`--steward-fold-summary-output`) so `record-lineage-steward-folds` marks them done. Only
codes on the steward list are accepted.

A steward approval may still come staged as a file (`stage-steward-decision`, no Spark,
`--steward-decisions`) until that path is retired; both are judged by the same `steward_rows`.
"""

from __future__ import annotations

import argparse
import base64
import functools
import hashlib
import json
import re
import sys
from datetime import date, datetime, timezone
from pathlib import Path
from typing import Any, Callable, Mapping, Sequence

import acceptance_gates
import code_go_kr_legal_dong as cg
import legal_dong_code_change_views as views
import lineage_review_queue as review_queue
import parcel_land
import vworld_parcel_editions as editions

JOB_NAME = "legal_dong_code_change_pairs"
CHANGE_CONTRACT = "silver.legal_dong_code_change"
SNAPSHOT_CONTRACT = "silver.legal_dong_code"
PROJECTION_SCHEMA = "foundation-platform.sigungu_crosswalk_projection.v2"
STEWARD_ID = re.compile(r"^[A-Za-z0-9._@-]{1,64}$")
DECISION_EXPORT_SCHEMA = "foundation-platform.legal_dong_steward_decisions.v1"
REVIEW_UNIT = "legal_dong"


def cadastral_sido(parcel_source: Mapping[str, Any]) -> list[str]:
    """The 시도 the served cadastral parcel set carries (`vworld_parcel_editions.cadastral_sido`)."""

    return editions.cadastral_sido(parcel_source)


def change_key(kind: str, source: str, old_code: str, new_code: str) -> str:
    return f"{kind}|{source}|{old_code}|{new_code}"


def decided_pairs(recorded: Sequence[Mapping[str, Any]]) -> list[dict[str, str]]:
    """Every pair in force in the change table, with its source: they stand in every later run until
    official evidence of the same change supersedes one (root ADR-0329). A superseded pair is not
    judged again."""

    superseded = views.superseded_pairs(recorded)
    return [
        {"old_code": row["old_code"], "new_code": row["new_code"], "source": row["source"],
         "rule_verdict": row.get("rule_verdict") or "", "detail": row.get("detail") or ""}
        for row in recorded
        if row["kind"] == views.PAIR and not views.is_superseded(row, superseded)
    ]


def supersession_rows(result: cg.PairingResult, derivation_run_id: str, now: datetime) -> list[dict[str, Any]]:
    """One `supersession` row per recorded derived pair the official evidence withdrew (root ADR-0329 §1).

    Its `old_code`/`new_code` name the withdrawn pair (the views leave that pair out), its `source` the
    evidence that withdrew it, its `effective_date` the change it corrects (the old code's 폐지일), and
    `detail` the audit record: which recorded row it withdraws, which pairs now stand for the old code
    (`superseded_by`, empty when the official rows split it), why, and what the official rows said.
    The ledger keeps the withdrawn row; `recorded_at_utc` is when the correction was made.
    """

    standing: dict[str, list[str]] = {}
    for pair in result.pairs:
        standing.setdefault(pair["old_code"], []).append(change_key(views.PAIR, pair["source"], pair["old_code"], pair["new_code"]))
    rows = []
    for item in result.superseded:
        old, new = item["old_code"], item["new_code"]
        detail = {
            "reason": "official_evidence_of_the_same_change",
            "supersedes": change_key(views.PAIR, item["source"], old, new),
            "superseded_source": item["source"],
            "superseded_by": sorted(standing.get(old, [])),
            "evidence": {"official_targets": item["official_targets"], "kind": item["kind"], "changed_on": item["changed_on"]},
        }
        rows.append(change_row(views.SUPERSESSION, views.OFFICIAL_SOURCE, old, new, derivation_run_id, now,
                               level=cg.code_level(old), effective_date=item["effective_date"], rule_verdict="superseded",
                               detail=json.dumps(detail, ensure_ascii=False, sort_keys=True)))
    return rows


def dated_steward_corrections(
    recorded: Sequence[Mapping[str, Any]],
    rows: Sequence[Mapping[str, str]],
    known: set[str],
    derivation_run_id: str,
    now: datetime,
) -> list[dict[str, Any]]:
    """A dated copy of every recorded steward pair stored without an effective date.

    Steward pairs recorded before the fix carried no date, so no lineage window held them and the
    derivation refused their 동 though a person had approved the pair. The ledger is append-only:
    the copy carries the code list's abolished date for OLD under its own key, and the views read a
    dated row before an undated one of the same pair. Nobody approves again.
    """

    abolished = {row["region_cd"]: row.get("abolished_date", "") for row in rows}
    out: list[dict[str, Any]] = []
    for row in recorded:
        if row.get("kind") != "pair" or row.get("effective_date") or not str(row.get("source") or "").startswith("steward:"):
            continue
        day = abolished.get(str(row["old_code"]), "")
        key = row["change_key"] + DATED_SUFFIX
        if not day or key in known:
            continue
        known.add(key)
        dated = change_row("pair", row["source"], row["old_code"], row["new_code"], derivation_run_id, now,
                           level=row.get("level"), effective_date=day, rule_verdict=row.get("rule_verdict"),
                           detail=row.get("detail"))
        out.append({**dated, "change_key": key})
    return out


# The change key of a dated copy of an undated steward pair (`dated_steward_corrections`).
DATED_SUFFIX = "|dated"


def pairing_run_id(table_source_record_id: str, now: datetime) -> str:
    """This run's `derivation_run_id`: the table it paired and the second it ran.

    The column is the change table's load unit (the ingest registry skips a unit it already holds),
    so it must be new on every run. Keyed on the table alone, a steward-only rerun on the same
    snapshot named the unit the first run had loaded and its new rows were skipped without an error.
    A row is recorded once by its `change_key` (the pair and its evidence), not by its run.
    """

    return f"code-go-kr-pairing:{table_source_record_id}:{now:%Y%m%dT%H%M%SZ}"


def change_row(kind: str, source: str, old: str, new: str, run_id: str, now: datetime, **fields: Any) -> dict[str, Any]:
    """One `silver.legal_dong_code_change` row; blank codes and fields are stored as null."""

    return {
        "change_key": change_key(kind, source, old, new), "kind": kind, "old_code": old or None,
        "new_code": new or None, "level": fields.get("level"), "effective_date": fields.get("effective_date") or None,
        "source": source, "rule_verdict": fields.get("rule_verdict"), "detail": fields.get("detail") or None,
        "derivation_run_id": run_id, "recorded_at_utc": now,
    }


def plan_derivation(
    rows: Sequence[Mapping[str, str]],
    recorded: Sequence[Mapping[str, Any]],
    contract: Mapping[str, Any],
    cadastral: Sequence[str],
    derivation_run_id: str,
    now: datetime,
    jibun: cg.JibunEvidence | cg.EditionEvidence | None = None,
    official_links: Sequence[tuple[str, str, str]] | None = None,
) -> dict[str, Any]:
    """Everything one run decides, without touching the lakehouse.

    Returns the change rows not yet recorded, the crosswalk the change table will hold once they
    are appended (its view over the recorded rows and these), the steward list and the counts.
    Pure, so the planted-failure tests drive it directly. `official_links` are the
    필지고유번호변동연혁 (old PNU, new PNU, 토지이동일자 YYYYMMDD) rows of the pairing window; None
    leaves that step off.
    """

    pairing = contract["pairing"]
    # Official evidence of the same change supersedes a recorded inference (root ADR-0329): the
    # official pair and the supersession row are appended together, in one load.
    result = cg.pair_changes(rows, decided_pairs(recorded), jibun, official_links,
                             float(pairing["jibun_overlap_min_share"]), cg.land_match_tolerance(contract))
    known = {row["change_key"] for row in recorded}
    fresh: list[dict[str, Any]] = []
    candidates = [
        change_row(views.PAIR, pair["source"], pair["old_code"], pair["new_code"], derivation_run_id, now,
                   level=pair["level"], effective_date=pair["effective_date"], rule_verdict=pair["rule_verdict"],
                   detail=pair["detail"])
        for pair in result.pairs
    ]
    for row in [*candidates, *supersession_rows(result, derivation_run_id, now)]:
        if row["change_key"] not in known:
            known.add(row["change_key"])
            fresh.append(row)
    fresh.extend(dated_steward_corrections(recorded, rows, known, derivation_run_id, now))

    crosswalk, crosswalk_review = views.sigungu_crosswalk_view([*recorded, *fresh], cadastral)
    review = result.review + crosswalk_review
    by_source: dict[str, int] = {}
    for pair in result.pairs:
        by_source[pair["rule_verdict"]] = by_source.get(pair["rule_verdict"], 0) + 1
    return {
        "fresh_changes": fresh,
        "crosswalk": crosswalk,
        "review": review,
        "counts": {
            "table_rows": len(rows),
            "pairs": len(result.pairs),
            "pairs_by_evidence": by_source,
            "jibun_evidence": evidence_label(jibun),
            "fresh_changes": len(fresh),
            "crosswalk_entries": len(crosswalk["sigungu"]),
            "governed_sido": [sido["new_code"] for sido in crosswalk["sido"]],
            "review_items": len(review),
            "review_by_status": {
                status: sum(1 for item in review if item.get("status", "steward") == status)
                for status in sorted({item.get("status", "steward") for item in review})
            },
            **awaiting_counts(review),
            # Parcels the official rows move without deciding a 동's pair (boundary adjustments), by old
            # code: parcel-lineage evidence, never a pair (root ADR-0156).
            "official_partial_moves": result.official_partial_moves,
            # Decisive official evidence dated outside a code's change window that names another code:
            # not this change's evidence, so no conflict, but each is on the review list for a person.
            "official_off_window_decisive": result.official_off_window_decisive,
            # The audit trail of root ADR-0329: recorded inferences this run withdrew (each also a
            # `supersession` row), this run's inferences the official evidence decided otherwise, and
            # steward pairs the official evidence contradicts (standing, and on the review list).
            "superseded_pairs": [{key: item[key] for key in ("old_code", "new_code", "source", "official_targets", "kind")}
                                 for item in result.superseded],
            "official_overruled_inferences": result.overruled,
            "steward_contradicted_by_official": result.steward_contradicted,
        },
    }


def awaiting_counts(review: Sequence[Mapping[str, Any]]) -> dict[str, dict[str, int]]:
    """The awaiting_data items by 시도 and by the evidence they wait for (which parcel edition, or
    the official record), for the daily summary and the steward list."""

    waiting = [item for item in review if item.get("status") == "awaiting_data"]
    by_sido: dict[str, int] = {}
    by_evidence: dict[str, int] = {}
    for item in waiting:
        by_sido[item["old_code"][:2]] = by_sido.get(item["old_code"][:2], 0) + 1
        what = item.get("waiting_for") or item.get("jibun") or "unknown"
        by_evidence[what] = by_evidence.get(what, 0) + 1
    return {"awaiting_by_sido": dict(sorted(by_sido.items())), "awaiting_by_evidence": dict(sorted(by_evidence.items()))}


def projection_document(
    plan: Mapping[str, Any], snapshot_date: str, snapshot_record: str, change_snapshot_id: str, now: datetime
) -> dict[str, Any]:
    """The file the hub exports read (root ADR-0143 §5): the crosswalk view of the change table at
    `change_snapshot_id`, old → new (ADR-0145)."""

    return {
        "schema_version": PROJECTION_SCHEMA,
        "built_at_utc": now.isoformat(),
        "legal_dong_snapshot_date": snapshot_date,
        "legal_dong_snapshot_record": snapshot_record,
        "change_table": CHANGE_CONTRACT,
        "change_table_snapshot_id": change_snapshot_id,
        "sido": plan["crosswalk"]["sido"],
        "sigungu": plan["crosswalk"]["sigungu"],
    }


def steward_rows(
    review: Sequence[Mapping[str, Any]],
    approvals: Sequence[str],
    steward: str,
    reason: str,
    table_codes: set[str] | None,
    derivation_run_id: str,
    now: datetime,
) -> list[dict[str, Any]]:
    """Steward rows for approvals of items on the current steward list; anything else is refused.

    `approvals` are `OLD=NEW`. OLD must be an open pair item whose status is `steward`: an item
    awaiting data, or a split, is the data's to decide (ADR-0144 §4). NEW must be one of its
    candidates when it has any, and a code the full table holds in every case (`table_codes`; None
    when staging a decision without the table, the pairing run checks it again). `reason` is
    optional: who, when and which pair are recorded either way (root ADR-0268).
    """

    if not STEWARD_ID.fullmatch(steward):
        raise ValueError(f"--steward must be a plain id: {steward!r}")
    open_pairs = {item["old_code"]: item for item in review if item["kind"] == "pair"}
    source = f"steward:{steward}"
    rows = []
    for approval in approvals:
        old, sep, new = approval.partition("=")
        if not sep or not cg.CODE_PATTERN.fullmatch(old) or not cg.CODE_PATTERN.fullmatch(new):
            raise ValueError(f"--approve takes OLD=NEW with two 10-digit codes: {approval!r}")
        item = open_pairs.get(old)
        if item is None:
            raise ValueError(f"{old} is not on the steward list; only listed changes can be approved")
        if item.get("status", "steward") != "steward":
            raise ValueError(f"{old} is {item['status']} ({item.get('jibun', '')}); the data decides it, not a steward (ADR-0144 §4)")
        if (table_codes is not None and new not in table_codes) or (item["candidates"] and new not in item["candidates"]):
            raise ValueError(f"{new} is not a candidate for {old} ({item['candidates'] or 'a code in the full table'})")
        # The pair takes effect when the code list says OLD was abolished, never on the day it was
        # decided or recorded: an undated pair is in no lineage window (`views.leaf_pairs`).
        if not item.get("as_of"):
            raise ValueError(f"{old} has no abolished date in the code list; an undated pair cannot be placed in any window")
        rows.append(change_row("pair", source, old, new, derivation_run_id, now, level=cg.code_level(old),
                               effective_date=item["as_of"], rule_verdict="steward", detail=reason.strip()))
    if not rows:
        raise ValueError("a steward decision needs at least one --approve")
    return rows


def rules_version() -> str:
    """The version of the rules a pairing applies: SHA-256 over every module this job loaded from its own
    directory (its whole import closure: this job, the pairing rules, the views, the edition and
    official-history readers) and the two contracts it reads. A deploy that changes any of them owes a
    re-pairing (the AWS lane `run-lineage-stewardship`), so a fixed rule reaches the record the same day,
    not only when new data arrives. Walked from this module's own top-level imports, so the host and
    the compute container compute the same value and a new import is covered by itself.
    """

    here = Path(__file__).resolve().parent
    seen: dict[str, Path] = {}
    todo = [sys.modules[__name__]]
    while todo:  # the modules this one imports at its top, and theirs, within this directory
        module = todo.pop()
        path = Path(module.__file__).resolve()
        if path.parent != here or module.__name__ in seen:
            continue
        seen[module.__name__] = path
        for value in vars(module).values():
            owner = value if isinstance(value, type(sys)) else sys.modules.get(getattr(value, "__module__", "") or "")
            if owner is not None and getattr(owner, "__file__", None) and owner.__name__ not in seen:
                todo.append(owner)
    modules = set(seen.values())
    digest = hashlib.sha256()
    for path in sorted(modules) + [cg.CONTRACT_PATH.resolve(), editions.contract_path().resolve()]:
        digest.update(path.name.encode("utf-8") + b"\0" + path.read_bytes() + b"\0")
    return digest.hexdigest()


# --- steward decisions ------------------------------------------------------------------------


def stage_steward_decision(argv: list[str]) -> int:
    """`stage-steward-decision`: write one steward decision file for the next pairing run (no Spark).

    The decision is checked against the steward list the last pairing run wrote, so an approval of a
    change that is not listed, or of a code that is not a candidate, is refused here, at the
    steward's terminal, not in the scheduled run. The file is immutable once written; the next run
    checks it again against the table and records it (`steward:<who>` rows) or sets it aside as
    rejected, and reports which.
    """

    parser = argparse.ArgumentParser(prog="stage-steward-decision")
    parser.add_argument("--review", required=True, help="steward-review.json the last pairing run wrote")
    parser.add_argument("--output-dir", required=True)
    parser.add_argument("--steward", required=True)
    parser.add_argument("--reason", default="")
    parser.add_argument("--approve", action="append", default=[])
    args = parser.parse_args(argv)
    now = datetime.now(timezone.utc).replace(microsecond=0)
    review = json.loads(Path(args.review).read_text(encoding="utf-8"))["review"]
    steward_rows(review, args.approve, args.steward, args.reason, None, "staging", now)
    decision = {"steward": args.steward, "reason": args.reason, "approve": args.approve, "staged_at_utc": now.isoformat()}
    out = Path(args.output_dir)
    out.mkdir(parents=True, exist_ok=True)
    path = out / f"{now:%Y%m%dT%H%M%SZ}-{args.steward}.json"
    with path.open("x", encoding="utf-8") as handle:  # never overwrite a decision
        handle.write(json.dumps(decision, ensure_ascii=False, indent=2) + "\n")
    print(path)
    return 0


def fold_steward_decisions(
    decisions: Sequence[tuple[str, Mapping[str, Any]]],
    review: Sequence[Mapping[str, Any]],
    table_codes: set[str],
    now: datetime,
) -> tuple[list[dict[str, Any]], dict[str, str]]:
    """The steward rows of every decision that still applies, and each decision's verdict.

    A decision the steward list no longer supports (the change was paired since, or the code left
    the table) is not recorded; its verdict says why, so the operator sees it instead of losing it.
    """

    rows: list[dict[str, Any]] = []
    verdicts: dict[str, str] = {}
    for name, decision in decisions:
        try:
            rows.extend(
                steward_rows(review, decision.get("approve", []), decision.get("steward", ""), decision.get("reason", ""),
                             table_codes, f"steward:{decision.get('steward', '')}:{Path(name).stem}", now)
            )
            verdicts[name] = "recorded"
        except ValueError as error:
            verdicts[name] = f"rejected: {error}"
    return rows, verdicts


def db_decisions(export: Mapping[str, Any]) -> list[tuple[str, dict[str, Any]]]:
    """The steward database's standing approvals (`export-legal-dong-steward-decisions`) as the
    decisions `fold_steward_decisions` judges: one per decision, named `db:<decision id>`, its steward
    the decider's principal id and its reason the decision's note (root ADR-0263)."""

    if export.get("schema_version") != DECISION_EXPORT_SCHEMA:
        raise ValueError(f"steward decision export is {export.get('schema_version')!r}, not {DECISION_EXPORT_SCHEMA}")
    if export.get("decision_count") != len(export.get("decisions", [])):
        raise ValueError("steward decision export is not whole: decision_count does not match its decisions")
    return [
        (f"db:{decision['decision_id']}",
         {"steward": decision["decided_by"], "reason": decision.get("note", ""),
          "approve": [f"{decision['old_code']}={decision['new_code']}"]})
        for decision in export["decisions"]
    ]


def fold_summary(verdicts: Mapping[str, str], derivation_run_id: str) -> dict[str, Any]:
    """The database decisions this run recorded, as `record-lineage-steward-folds` reads them."""

    ids = sorted(name.removeprefix("db:") for name, verdict in verdicts.items()
                 if name.startswith("db:") and verdict == "recorded")
    return {"derivation_run_id": derivation_run_id, "decision_ids": ids}


def review_handoff(
    review: Sequence[Mapping[str, Any]],
    rows: Sequence[Mapping[str, str]],
    official_read: bool,
    official_partial_moves: Mapping[str, int],
    now: datetime,
) -> dict[str, Any]:
    """The steward list as the steward database loads it (root ADR-0263): one item per open `pair`,
    its candidates with their names and creation dates from the table, and what the run recorded
    about it (`stewardship_domain::LegalDongEvidence`). Other review kinds are a person's reading
    (runbook `legal-dong-code-changes.md`), never a pair to approve, so they stay in the file only."""

    by_code = {row["region_cd"]: row for row in rows}
    items = []
    for item in review:
        if item["kind"] != "pair":
            continue
        old = item["old_code"]
        candidates = [
            {"code": code, "name": by_code.get(code, {}).get("full_name", ""),
             "created_date": by_code.get(code, {}).get("created_date", "")}
            for code in item["candidates"]
        ]
        candidates_json = json.dumps(candidates, ensure_ascii=False, sort_keys=True)
        evidence = {
            "name": item.get("name", ""), "level": item.get("level", ""), "abolished_date": item.get("as_of", ""),
            "rule": item.get("reason", ""), "jibun": item.get("jibun", ""),
            "split_into": {code: int(count) for code, count in sorted(item.get("split_into", {}).items())},
            "waiting_for": item.get("waiting_for", ""),
            "official_history": "read" if official_read else "not_collected",
            "official_partial_moves": int(official_partial_moves.get(old, 0)),
        }
        status = item["status"]
        items.append(review_queue.ReviewItem(
            item_id=review_queue.item_id(REVIEW_UNIT, old), subject_code=old, status=status,
            candidates_json=candidates_json, evidence_etag=review_queue.evidence_etag(status, candidates_json),
            from_snapshot_id="", to_snapshot_id="",
            evidence_json=json.dumps(evidence, ensure_ascii=False, sort_keys=True),
        ))
    return review_queue.handoff_document(items, REVIEW_UNIT, now.isoformat())


# --- inputs -----------------------------------------------------------------------------------


def evidence_codes(rows: Sequence[Mapping[str, str]]) -> tuple[set[str], set[str]]:
    """The 동·리 whose 지번 the pairing can use: (the abolished ones with a
    폐지일, the current ones with a 생성일). Only these are read from the parcel snapshots."""

    before = {row["region_cd"] for row in rows if row["status"] == cg.ABOLISHED and row.get("abolished_date", "")
              and cg.code_level(row["region_cd"]) in cg.LEAF_LEVELS}
    after = {row["region_cd"] for row in rows if row["status"] == cg.EXISTS and row.get("created_date", "")
             and cg.code_level(row["region_cd"]) in cg.LEAF_LEVELS}
    return before, after


Parcel = tuple[str, str, float]
"""One parcel as the 지번 step reads it: (PNU, 지목, area m²)."""


def edition_evidence(
    rows: Sequence[Mapping[str, str]],
    parcel_source: Mapping[str, Any],
    parcels_of: Callable[[str, set[str], set[str] | None], list[Parcel] | None],
) -> cg.EditionEvidence:
    """Each abolished 동·리's 지번 evidence from the two editions that bracket its own abolition.

    The editions are the source contract's (`vworld_parcel_editions.bracketing`): the latest one
    extracted wholly before the abolition and the earliest wholly after it, so a 2026-01 merger and
    a 2026-07 one are each read across their own change, not across one pair chosen for all.
    `parcels_of(edition, codes, lots)` returns that edition's parcels (PNU, 지목, area) under `codes`
    (and, when `lots` is given, only those whose 지번 is in it), or None when the edition is not in
    the parcel table. The 지목 and area let the step count a lot only where it is the same land in
    both (`code_go_kr_legal_dong.same_land`). The later edition is read for the 지번 the abolished
    동 held only: a 지번 none of them held cannot count toward any overlap, and the codes created
    hold whole provinces (2026-07's 전남광주 is 6.3 million parcels) where the
    abolished 동 hold thousands. Either way a missing edition is not read as "no parcels": the code
    waits, and its reason names the edition it needs (ADR-0144 §4).
    """

    before_codes, after_codes = evidence_codes(rows)
    abolished_on = {row["region_cd"]: row["abolished_date"] for row in rows if row["region_cd"] in before_codes}
    by_pair: dict[tuple[str, str], set[str]] = {}
    awaiting: dict[str, str] = {}
    for code, day in sorted(abolished_on.items()):
        before, after = editions.bracketing(parcel_source, day)
        if before is None or after is None:
            side = "before" if before is None else "after"
            awaiting[code] = f"needs a parcel edition extracted {side} {day}; the source contract holds none"
            continue
        by_pair.setdefault((before, after), set()).add(code)
    by_code: dict[str, cg.JibunEvidence] = {}
    for (before, after), codes in sorted(by_pair.items()):
        before_parcels = parcels_of(before, codes, None)
        before_sets = cg.land_sets(before_parcels or [], codes)
        after_parcels = parcels_of(after, after_codes, {lot for lands in before_sets.values() for lot in lands})
        missing = [name for name, read in ((before, before_parcels), (after, after_parcels)) if read is None]
        if missing:
            named = ", ".join(f"{name} ({editions.snapshot_id(parcel_source, name)})" for name in missing)
            for code in codes:
                awaiting[code] = f"needs parcel edition {named}, which is not loaded into the parcel table"
            continue
        label = f"{editions.snapshot_id(parcel_source, before)}->{editions.snapshot_id(parcel_source, after)}"
        evidence = cg.JibunEvidence(before_sets, cg.land_sets(after_parcels, after_codes), label)
        for code in codes:
            by_code[code] = evidence
    return cg.EditionEvidence(by_code, awaiting)


def evidence_label(jibun: cg.JibunEvidence | cg.EditionEvidence | None) -> str:
    """What the 지번 step read, for the summary: off, one pair, or the edition pairs and how many wait."""

    if jibun is None:
        return "off"
    if isinstance(jibun, cg.JibunEvidence):
        return jibun.label
    pairs = sorted({evidence.label for evidence in jibun.by_code.values()})
    return f"editions[{', '.join(pairs) or 'none'}] awaiting={len(jibun.awaiting)}"


POLYGON_GATE = "legal_dong_pairing_land_polygons"


class PolygonsRefused(ValueError):
    """A read of an edition whose boundaries are not polygons past the acceptance gate's bound."""


def drop_non_polygons(parcels: Sequence[tuple[str, str, float | None]], edition: str, bound: acceptance_gates.Bound,
                      read: dict[str, dict[str, int]]) -> list[Parcel]:
    """The parcels with an area; those whose boundary is not a polygon (area None) are skipped: they
    cannot count as the same land. `read[edition]` counts the rows read and skipped, the measure of the
    acceptance gate legal_dong_pairing_land_polygons; a read whose share skipped is past `bound` refuses
    the run, since then the column, not a few rows, is wrong."""

    kept = [(pnu, jimok, area) for pnu, jimok, area in parcels if area is not None]
    dropped = len(parcels) - len(kept)
    counted = read.setdefault(edition, {"rows": 0, "skipped": 0})
    counted["rows"] += len(parcels)
    counted["skipped"] += dropped
    if dropped and not bound.admits(dropped / len(parcels)):
        raise PolygonsRefused(f"{edition}: {dropped} of {len(parcels)} parcel boundaries read are not polygons; the "
                              f"acceptance gate {POLYGON_GATE} admits {bound}")
    return kept


def skipped_of(read: Mapping[str, Mapping[str, int]]) -> dict[str, int]:
    """The boundaries skipped by edition, of the editions that had any (the run's summary)."""
    return {name: counts["skipped"] for name, counts in sorted(read.items()) if counts["skipped"]}


def relay_polygons(read: Mapping[str, Mapping[str, int]], bound: acceptance_gates.Bound, passed: bool) -> None:
    """The gate's verdict on the editions read, handed to the command that started the rules: they run as its child
    without the Dagster Pipes session (run-lineage-stewardship's `child`, pipes::child_of_the_run), which reports it on
    the table the list names for the gate."""
    (table,) = acceptance_gates.tables(POLYGON_GATE)
    acceptance_gates.relay_verdict(POLYGON_GATE, table, passed, {
        "editions": {name: dict(counts) for name, counts in sorted(read.items())}, "bound": str(bound)})


def _read_link_file(path: str) -> list[tuple[str, str, str]]:
    """`--official-links`: one `OLD_PNU NEW_PNU YYYYMMDD` link (the 토지이동일자) per line."""

    links = []
    for number, line in enumerate(Path(path).read_text(encoding="utf-8").splitlines(), start=1):
        if not line.strip():
            continue
        parts = line.split()
        if (len(parts) != 3 or not all(len(part) == 19 and part.isdigit() for part in parts[:2])
                or not re.fullmatch(r"\d{8}", parts[2])):
            raise ValueError(f"{path}:{number}: expected 'OLD_PNU NEW_PNU YYYYMMDD', two 19-digit PNUs and the date")
        links.append((parts[0], parts[1], parts[2]))
    return links


def _read_parcel_file(path: str) -> list[Parcel]:
    """`PNU<TAB>지목<TAB>area m²` per line, the columns `_snapshot_parcels` reads from the table."""

    parcels = []
    for line in Path(path).read_text(encoding="utf-8").splitlines():
        if line.strip():
            pnu, jimok, area = line.rstrip("\n").split("\t")
            parcels.append((pnu.strip(), jimok.strip(), float(area)))
    return parcels


def _local_parcels(files: Mapping[str, str], edition: str, codes: set[str], lots: set[str] | None) -> list[Parcel] | None:
    """`--edition-pnus` standing in for the parcel table, with the same filters the table read applies."""

    if edition not in files:
        return None
    return [p for p in _read_parcel_file(files[edition])
            if p[0][:10] in codes and (lots is None or (cg.pl.PNU_PATTERN.fullmatch(p[0]) and cg.pl.lot(p[0]) in lots))]


# --- the lakehouse, as the publisher exported it (root ADR-0559) --------------------------------

SNAPSHOT_FILE, RECORDED_FILE, LINKS_FILE = "snapshot.json", "recorded.json", "official-links.txt"
REQUESTS_FILE, PARCELS_FILE = "parcel-requests.json", "parcels.json"
APPEND_FILE, PLAN_FILE, HELD_FILE, APPENDED_FILE = "append.jsonl", "plan.json", "held.json", "appended.json"
SNAPSHOT_COLUMNS = ("region_cd", "full_name", "status", "parent_cd", "created_date", "abolished_date")


def _load(path: Path) -> Any:
    return json.loads(path.read_text(encoding="utf-8"))


def exported_snapshot(inputs: Path, snapshot_date: str, record: str, contract: Mapping[str, Any]) -> list[dict[str, str]]:
    """The full table's rows of one snapshot (`snapshot.json`), blanks for nulls."""

    rows = [{name: (row.get(name) or "") for name in SNAPSHOT_COLUMNS} for row in _load(inputs / SNAPSHOT_FILE)]
    if not rows:
        raise ValueError(f"{SNAPSHOT_CONTRACT} holds no rows of {record} on {snapshot_date}")
    cg.check_table_size(len(rows), None)
    return rows


def _request_key(edition: str, codes: set[str], lots: set[str] | None) -> list[Any]:
    return [edition, hashlib.sha256("\n".join(sorted(codes)).encode()).hexdigest(), lots is not None]


def parcel_requests(rows: Sequence[Mapping[str, str]], parcel_source: Mapping[str, Any]) -> list[dict[str, Any]]:
    """The parcel reads `edition_evidence` will ask for, in its order (`parcel-requests.json`): the
    edition, its snapshot id, the 동 codes, and for a later edition the request whose 지번 bound it
    (`lots_of`). The publisher answers each with the parcels under those codes (a superset of the 지번
    asked for is fine: `exported_parcels` applies the exact filter)."""

    requests: list[dict[str, Any]] = []

    def record(name: str, codes: set[str], lots: set[str] | None) -> list[Parcel]:
        requests.append({"edition": name, "snapshot_id": editions.snapshot_id(parcel_source, name), "codes": sorted(codes),
                         "key": _request_key(name, codes, lots), "lots_of": None if lots is None else len(requests) - 1})
        return []

    edition_evidence(rows, parcel_source, record)
    return requests


def exported_parcels(inputs: Path, bound: acceptance_gates.Bound, read_counts: dict[str, dict[str, int]],
                     name: str, codes: set[str], lots: set[str] | None) -> list[Parcel] | None:
    """One edition's parcels as `edition_evidence` asks for them, from the publisher's answer to the
    request of the same edition and codes: None when the parcel table holds no row of that edition (an
    edition not loaded is not "no parcels"), else (PNU, 지목, area m²) of the rows under `codes` (and
    with a 지번 in `lots` when given). The 지목 is read from `jibun` and the area from the boundary
    (`parcel_land`), row by row as the file is read; a boundary that is not a polygon is skipped and
    counted (`drop_non_polygons`). An answer with no file holds no row (a shadow run's publisher asks
    only for its 시도's codes)."""

    key = _request_key(name, codes, lots)
    requests, answers = _load(inputs / REQUESTS_FILE), _load(inputs / PARCELS_FILE)
    found = [index for index, request in enumerate(requests) if request["key"] == key]
    if not found or len(answers) != len(requests):
        raise ValueError(f"the publisher exported no parcels of {name} for these {len(codes)} codes; export them again")
    answer = answers[found[0]]
    if not answer["present"]:
        return None
    # No file: the publisher read nothing for it, as a shadow run does for the codes outside its 시도.
    if not codes or (lots is not None and not lots) or answer["file"] is None:
        return []
    read: list[tuple[str, str, float | None]] = []
    with (inputs / answer["file"]).open(encoding="utf-8") as lines:
        for line in lines:
            row = json.loads(line)
            pnu = row["pnu"]
            if pnu[:10] in codes and (lots is None or (cg.pl.PNU_PATTERN.fullmatch(pnu) and cg.pl.lot(pnu) in lots)):
                read.append((pnu, sys.intern(parcel_land.jimok_of(row["jibun"])),
                             parcel_land.polygon_area_m2(base64.b64decode(row["wkb"]))))
    return drop_non_polygons(read, name, bound, read_counts)


def append_lines(steward: Sequence[Mapping[str, Any]], changes: Sequence[Mapping[str, Any]]) -> list[str]:
    """`append.jsonl`: the rows to append, one per line in load order (each steward decision file is
    its own load unit, then the run's changes), with which of the two it is and the instant as epoch microseconds."""

    from platform_contracts import column_names, load_lakehouse_contract  # noqa: PLC0415

    names = [name for name in column_names(load_lakehouse_contract(CHANGE_CONTRACT)) if name != "recorded_at_utc"]
    ordered = ([("steward", row) for _, rows_of_one in _group_by_run(steward) for row in rows_of_one]
               + [("change", row) for row in changes])
    return [json.dumps({**{name: row.get(name) for name in names}, "seq": seq, "what": what,
                        "recorded_at_us": int(row["recorded_at_utc"].timestamp()) * 1_000_000}, ensure_ascii=False)
            for seq, (what, row) in enumerate(ordered)]



def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--snapshot-date", required=True, help="YYYY-MM-DD of the full-table snapshot to pair.")
    parser.add_argument("--table-source-record-id", required=True, help="The Bronze key of that full table.")
    parser.add_argument("--table-html", help="With --validate-only: the local full table instead of the snapshot table.")
    parser.add_argument("--recorded-changes", help="With --validate-only: a JSON list of recorded change rows.")
    parser.add_argument("--jibun-evidence", choices=("off", "editions"), default="off",
                        help="editions: read each change across the parcel editions bracketing it (the source contract).")
    parser.add_argument("--edition-pnus", action="append", default=[], metavar="EDITION=FILE",
                        help="With --validate-only: PNU<TAB>지목<TAB>area m² per line of that edition, standing in for the parcel table.")
    parser.add_argument("--inputs", help="The lakehouse's rows as the publisher exported them (the run's work folder).")
    parser.add_argument("--emit-appended", action="store_true",
                        help="With --inputs, after the publisher appended the plan: write the projection, the steward "
                             "list and the summary from the table as it now stands.")
    parser.add_argument("--official-history-table",
                        help="The 필지고유번호변동연혁 table (namespace.table) whose links dated in the pairing window "
                             "are the official step (root ADR-0150), exported as official-links.txt. Off without it.")
    parser.add_argument("--official-links", help="With --validate-only and --table-html: 'OLD_PNU NEW_PNU YYYYMMDD' per line, the window's links.")
    parser.add_argument("--steward-decisions", help="A directory of staged steward decision files to fold in.")
    parser.add_argument("--steward-decision-export",
                        help="The steward database's standing approvals (export-legal-dong-steward-decisions) to fold in.")
    parser.add_argument("--review-handoff-output", help="The steward list as the steward database loads it.")
    parser.add_argument("--steward-fold-summary-output",
                        help="The database decisions this run recorded, for record-lineage-steward-folds.")
    parser.add_argument("--projection-output")
    parser.add_argument("--review-output")
    parser.add_argument("--summary-output")
    parser.add_argument("--validate-only", action="store_true")
    args = parser.parse_args(argv)
    if bool(args.inputs) == bool(args.table_html):
        parser.error("the run reads either --inputs (the publisher's export) or --table-html (a local table)")
    if args.emit_appended and (args.validate_only or not args.inputs):
        parser.error("--emit-appended follows the publisher's append: it needs --inputs and no --validate-only")
    if args.official_links and not (args.validate_only and args.table_html):
        parser.error("--official-links stands in for the history table: it needs --validate-only and --table-html")
    args.edition_pnu_files = {}
    for value in args.edition_pnus:
        name, sep, path = value.partition("=")
        if not sep or not editions.EDITION.fullmatch(name) or not path or name in args.edition_pnu_files:
            parser.error(f"--edition-pnus takes EDITION=FILE once per edition: {value!r}")
        args.edition_pnu_files[name] = path
    if args.edition_pnu_files and not (args.validate_only and args.table_html and args.jibun_evidence == "editions"):
        parser.error("--edition-pnus stands in for the parcel table: it needs --validate-only, --table-html and "
                     "--jibun-evidence editions")
    date.fromisoformat(args.snapshot_date)
    if (args.table_html or args.recorded_changes) and not args.validate_only:
        parser.error("--table-html and --recorded-changes stand in for the lakehouse: they need --validate-only")
    return args


def _write_json(path: str | None, value: Any) -> None:
    if path:
        Path(path).write_text(json.dumps(value, ensure_ascii=False, indent=2, sort_keys=True, default=str) + "\n", encoding="utf-8")


def _read_decisions(directory: str | None, export: str | None = None) -> list[tuple[str, dict[str, Any]]]:
    staged = [(path.name, json.loads(path.read_text(encoding="utf-8")))
              for path in sorted(Path(directory).glob("*.json"))] if directory else []
    return staged + (db_decisions(json.loads(Path(export).read_text(encoding="utf-8"))) if export else [])


def _emit(args: argparse.Namespace, plan: Mapping[str, Any], snapshot_id: str, now: datetime, summary: dict[str, Any],
          rows: Sequence[Mapping[str, str]], official_read: bool) -> None:
    _write_json(args.projection_output, projection_document(plan, args.snapshot_date, args.table_source_record_id, snapshot_id, now))
    _write_json(args.review_output, {"review": plan["review"], **awaiting_counts(plan["review"])})
    _write_json(args.review_handoff_output,
                review_handoff(plan["review"], rows, official_read, plan["counts"]["official_partial_moves"], now))
    _write_json(args.steward_fold_summary_output, fold_summary(summary.get("steward_decisions", {}), summary["run_id"]))
    _write_json(args.summary_output, {**summary, "rules_version": rules_version()})
    print("legal-dong-code-change-pairs-summary-json " + json.dumps(summary, ensure_ascii=False, sort_keys=True, default=str))


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    if argv[:1] == ["rules-version"]:
        print(rules_version())
        return 0
    if argv[:1] == ["stage-steward-decision"]:
        return stage_steward_decision(argv[1:])
    if argv[:1] == ["parcel-requests"]:  # parcel-requests INPUTS_DIR
        inputs = Path(argv[1])
        snapshot = [{name: (row.get(name) or "") for name in SNAPSHOT_COLUMNS} for row in _load(inputs / SNAPSHOT_FILE)]
        _write_json(str(inputs / REQUESTS_FILE),
                    parcel_requests(snapshot, editions.load()))
        return 0
    args = parse_args(argv)
    now = datetime.now(timezone.utc).replace(microsecond=0)
    contract = cg.load_source_contract()
    parcel_source = editions.load()
    cadastral = cadastral_sido(parcel_source)
    run_id = pairing_run_id(args.table_source_record_id, now)
    decisions = _read_decisions(args.steward_decisions, args.steward_decision_export)

    if args.validate_only and args.table_html:
        rows = cg.parse_full_table_html(Path(args.table_html).read_text(encoding="utf-8"), contract)
        recorded = json.loads(Path(args.recorded_changes).read_text(encoding="utf-8")) if args.recorded_changes else []
        jibun = None
        if args.jibun_evidence == "editions":
            files = args.edition_pnu_files
            jibun = edition_evidence(rows, parcel_source,
                                     lambda name, codes, lots: _local_parcels(files, name, codes, lots))
        official = _read_link_file(args.official_links) if args.official_links else None
        plan = plan_derivation(rows, recorded, contract, cadastral, run_id, now, jibun, official)
        steward, verdicts = fold_steward_decisions(decisions, plan["review"], {row["region_cd"] for row in rows}, now)
        if steward:
            plan = plan_derivation(rows, recorded + steward, contract, cadastral, run_id, now, jibun, official)
        _emit(args, plan, "validate-only", now, {"job": JOB_NAME, "status": "validated", "run_id": run_id,
                                                 "steward_decisions": verdicts, **plan["counts"]}, rows, official is not None)
        return 0

    inputs = Path(args.inputs)
    if args.emit_appended:
        return _emit_appended(args, inputs, cadastral)
    rows = exported_snapshot(inputs, args.snapshot_date, args.table_source_record_id, contract)
    jibun = None
    polygons: dict[str, dict[str, int]] = {}
    if args.jibun_evidence == "editions":
        bound = acceptance_gates.threshold(POLYGON_GATE, "non_polygon_share")
        try:
            jibun = edition_evidence(rows, parcel_source, functools.partial(exported_parcels, inputs, bound, polygons))
        except PolygonsRefused:
            relay_polygons(polygons, bound, passed=False)
            raise
        if polygons:
            relay_polygons(polygons, bound, passed=True)
    official = _read_link_file(str(inputs / LINKS_FILE)) if args.official_history_table else None
    recorded = _load(inputs / RECORDED_FILE)
    plan = plan_derivation(rows, recorded, contract, cadastral, run_id, now, jibun, official)
    evidence_read = {"official_parcel_links": len(official) if official is not None else "off",
                     "non_polygon_parcels_skipped": skipped_of(polygons)}
    # Steward decisions are judged against the list as it stands before them, then recorded,
    # then the pairing runs again so today's projection already carries them.
    steward, verdicts = fold_steward_decisions(decisions, plan["review"], {row["region_cd"] for row in rows}, now)
    known = {row["change_key"] for row in recorded}
    steward = [row for row in steward if row["change_key"] not in known]
    if steward:
        plan = plan_derivation(rows, recorded + steward, contract, cadastral, run_id, now, jibun, official)
    if args.validate_only:  # the lakehouse as it stands, read and judged; nothing written to it
        _emit(args, plan, "validate-only", now, {"job": JOB_NAME, "status": "validated", "reads": "lakehouse", "run_id": run_id,
                                                 "steward_decisions": verdicts, **evidence_read, **plan["counts"],
                                                 "would_append": [{k: row[k] for k in ("old_code", "new_code", "level", "source", "detail")}
                                                                  for row in plan["fresh_changes"]]},
              rows, official is not None)
        return 0
    # The publisher appends these (each steward decision file its own load, then the changes) and
    # reads the table back; `--emit-appended` then writes what the table says.
    (inputs / APPEND_FILE).write_text("".join(line + "\n" for line in append_lines(steward, plan["fresh_changes"])), encoding="utf-8")
    _write_json(str(inputs / PLAN_FILE), {
        "now": now.isoformat(), "run_id": run_id, "official_read": official is not None,
        "plan": {name: plan[name] for name in ("crosswalk", "review", "counts")},
        "summary": {"steward_decisions": verdicts, **evidence_read},
    })
    print(f"legal-dong-code-change-pairs-planned steward_rows={len(steward)} change_rows={len(plan['fresh_changes'])}")
    return 0


def _emit_appended(args: argparse.Namespace, inputs: Path, cadastral: Sequence[str]) -> int:
    """The second half of a run, after `append-legal-dong-code-changes` appended the plan.

    The projection is the crosswalk view of the table as it now stands (`held.json`), read back, not
    the plan held in a file: the projection can then only say what the table says. It names the
    table's current snapshot ("" while it has none): the hub exports compare it with the catalog's,
    so a projection the table has moved past is refused there.
    """

    planned, appended = _load(inputs / PLAN_FILE), _load(inputs / APPENDED_FILE)
    plan, now = planned["plan"], datetime.fromisoformat(planned["now"])
    crosswalk, crosswalk_review = views.sigungu_crosswalk_view(_load(inputs / HELD_FILE), cadastral)
    if json.loads(json.dumps(crosswalk)) != plan["crosswalk"]:
        raise ValueError(f"{CHANGE_CONTRACT} read back a crosswalk other than the one this run planned; "
                         "another writer appended to it meanwhile. Run the pairing again.")
    rows = exported_snapshot(inputs, args.snapshot_date, args.table_source_record_id, cg.load_source_contract())
    change_snapshot = appended["change_table_snapshot_id"]
    _emit(args, plan, change_snapshot, now, {
        "job": JOB_NAME, "status": "ready", "run_id": planned["run_id"], "changes_appended": appended["changes_appended"],
        "steward_rows_appended": appended["steward_rows_appended"],
        "change_table_snapshot_id": change_snapshot, "crosswalk_review_items": len(crosswalk_review),
        **planned["summary"], **plan["counts"],
    }, rows, planned["official_read"])
    return 0


def _group_by_run(rows: Sequence[Mapping[str, Any]]) -> list[tuple[str, list[Mapping[str, Any]]]]:
    """Steward rows by decision file: each file is its own load (its own `derivation_run_id`)."""

    groups: dict[str, list[Mapping[str, Any]]] = {}
    for row in rows:
        groups.setdefault(row["derivation_run_id"], []).append(row)
    return sorted(groups.items())


if __name__ == "__main__":
    sys.exit(main())
