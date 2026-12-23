#!/usr/bin/env python3
"""Canonical JSON projections for the public GitHub repository policy."""

from __future__ import annotations

import argparse
import copy
import json
import sys
from pathlib import Path
from typing import Any


def reject_duplicate_object_keys(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    value: dict[str, Any] = {}
    for key, item in pairs:
        if key in value:
            raise ValueError(f"duplicate JSON object key: {key}")
        value[key] = item
    return value


def load_json(path: str) -> Any:
    if path == "-":
        return json.load(sys.stdin, object_pairs_hook=reject_duplicate_object_keys)
    with Path(path).open(encoding="utf-8") as handle:
        return json.load(handle, object_pairs_hook=reject_duplicate_object_keys)


def canonical_dump(value: Any) -> None:
    json.dump(value, sys.stdout, ensure_ascii=False, indent=2, sort_keys=True)
    sys.stdout.write("\n")


def sort_json_values(values: list[Any]) -> list[Any]:
    return sorted(values, key=lambda value: json.dumps(value, sort_keys=True))


def normalize_ruleset(value: dict[str, Any]) -> dict[str, Any]:
    normalized: dict[str, Any] = {
        "name": value["name"],
        "target": value["target"],
        "enforcement": value["enforcement"],
        "bypass_actors": sort_json_values(copy.deepcopy(value.get("bypass_actors", []))),
        "conditions": copy.deepcopy(value["conditions"]),
        "rules": [],
    }

    ref_name = normalized["conditions"].get("ref_name")
    if isinstance(ref_name, dict):
        for key in ("include", "exclude"):
            if isinstance(ref_name.get(key), list):
                ref_name[key] = sorted(ref_name[key])

    for source_rule in value["rules"]:
        rule: dict[str, Any] = {"type": source_rule["type"]}
        if "parameters" in source_rule:
            parameters = copy.deepcopy(source_rule["parameters"])
            if isinstance(parameters.get("allowed_merge_methods"), list):
                parameters["allowed_merge_methods"] = sorted(
                    parameters["allowed_merge_methods"]
                )
            dismissal = parameters.get("dismissal_restriction")
            if isinstance(dismissal, dict) and isinstance(
                dismissal.get("allowed_actors"), list
            ):
                dismissal["allowed_actors"] = sort_json_values(
                    dismissal["allowed_actors"]
                )
            reviewers = parameters.get("required_reviewers")
            if isinstance(reviewers, list):
                for reviewer in reviewers:
                    if isinstance(reviewer, dict) and isinstance(
                        reviewer.get("file_patterns"), list
                    ):
                        reviewer["file_patterns"] = sorted(reviewer["file_patterns"])
                parameters["required_reviewers"] = sort_json_values(reviewers)
            checks = parameters.get("required_status_checks")
            if isinstance(checks, list):
                parameters["required_status_checks"] = sorted(
                    checks,
                    key=lambda check: (
                        check.get("context", ""),
                        check.get("integration_id", -1),
                    ),
                )
            rule["parameters"] = parameters
        normalized["rules"].append(rule)

    normalized["rules"].sort(key=lambda rule: rule["type"])
    return normalized


def ruleset_summaries(values: list[dict[str, Any]], *, expected: bool) -> list[dict[str, Any]]:
    summaries = []
    for value in values:
        summaries.append(
            {
                "name": value["name"],
                "target": value["target"],
                "enforcement": value["enforcement"],
                "source_type": "Repository" if expected else value["source_type"],
            }
        )
    return sorted(summaries, key=lambda value: value["name"])


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser()
    subparsers = parser.add_subparsers(dest="command", required=True)

    canonical = subparsers.add_parser("canonical")
    canonical.add_argument("path")

    ruleset = subparsers.add_parser("normalize-ruleset")
    ruleset.add_argument("path")

    summaries = subparsers.add_parser("ruleset-summaries")
    summaries.add_argument("--expected", action="store_true")
    summaries.add_argument("paths", nargs="+")
    return parser.parse_args()


def main() -> int:
    # Git Bash invokes the Windows Python build on developer hosts. Force LF so
    # canonical policy output is byte-identical to Linux CI output.
    sys.stdout.reconfigure(newline="\n")
    args = parse_args()
    try:
        if args.command == "ruleset-summaries":
            loaded = [load_json(path) for path in args.paths]
            values = loaded if args.expected else loaded[0]
            if not isinstance(values, list):
                raise ValueError("actual ruleset summary input must be a JSON array")
            canonical_dump(ruleset_summaries(values, expected=args.expected))
            return 0

        value = load_json(args.path)
        if args.command == "canonical":
            canonical_dump(value)
        elif args.command == "normalize-ruleset":
            canonical_dump(normalize_ruleset(value))
    except (KeyError, OSError, TypeError, UnicodeError, ValueError) as error:
        print(f"FAIL github-policy-json: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
