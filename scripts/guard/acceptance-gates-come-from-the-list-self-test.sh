#!/usr/bin/env bash
# Proves acceptance-gates-come-from-the-list.sh (root ADR-0647) passes a gate whose code reads its numbers from
# the list, and refuses a bound written as a number in gate code, a list entry without its reason, a gate its
# code never names, a number no code reads, a gate on a table no contract has or on tables out of order, and a
# definition that declares a gate's check itself.
set -euo pipefail
. "$(dirname "$0")/lib/fixture-repo.sh"

guard="$(cd "$(dirname "$0")" && pwd)/acceptance-gates-come-from-the-list.sh"
fixture_root
test_root="$FIXTURE_ROOT"
trap 'rm -rf -- "$test_root"' EXIT

fail() {
  echo "FAIL acceptance-gates-come-from-the-list-self-test: $*" >&2
  exit 1
}

area=platforms/foundation-platform
list=$area/infra/lakehouse/contracts/acceptance-gates.contract.json
code=$area/src/synthetic_gate.py

# A fixture tree in $1: one gate, its Python reader, and a Dagster check module.
build() {
  local repo="$1"
  mkdir -p "$repo/$area/infra/lakehouse/contracts" "$repo/$area/src" "$repo/$area/orchestration/dagster"
  cat >"$repo/$list" <<'JSON'
{"schema_version": "foundation-platform.acceptance_gates.v1",
 "gates": [{"id": "synthetic_share", "name": "Synthetic share", "type": "custom", "engine": "foundation",
            "dimension": "completeness", "severity": "error", "description": "A synthetic gate.",
            "implementation": {"evaluatedBy": ["platforms/foundation-platform/src/synthetic_gate.py"],
                               "thresholds": {"share": {"measure": "a share", "mustBeLessOrEqualTo": 0.5,
                                                        "unit": "share", "reason": "synthetic"}},
                               "arguments": {"floor": {"value": 50, "unit": "rows", "reason": "synthetic"}}}}]}
JSON
  cat >"$repo/$code" <<'PY'
import acceptance_gates

GATE = "synthetic_share"
SHARE = acceptance_gates.threshold(GATE, "share")
FLOOR = acceptance_gates.argument(GATE, "floor")


def judge(rows, share):
    return rows >= FLOOR and SHARE.admits(share) and share > 0.0 and share <= 1.0
PY
  printf 'def check():
    return "ok"  # 0.25 in a comment is no bound
' >"$repo/$area/orchestration/dagster/synthetic_checks.py"
  printf '{"contracts": {"gold.synthetic_panel": {}, "gold.synthetic_kind": {}}}\n' \
    >"$repo/$area/infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json"
  printf '{"files": {"synthetic_file": {}}}\n' >"$repo/$area/infra/lakehouse/contracts/data-go-kr-file-data.contract.json"
}

# Makes the fixture's gate one keyed by $4 (table when not given), its thresholds named $2 (a JSON object body)
# and its default $3 (none when empty).
keyed() {
  local repo="$1" thresholds="$2" default="$3" kind="${4:-table}"
  python3 - "$repo/$list" "$thresholds" "$default" "$kind" <<'PY'
import json, sys
path, thresholds, default, kind = sys.argv[1], json.loads("{" + sys.argv[2] + "}"), sys.argv[3], sys.argv[4]
declared = json.load(open(path, encoding="utf-8"))
implementation = declared["gates"][0]["implementation"]
implementation.update(keyedBy=kind, thresholds=thresholds, **({"default": default} if default else {}))
json.dump(declared, open(path, "w", encoding="utf-8"))
PY
}

# Makes the fixture's gate a check of the tables $2 (a JSON list).
gate_tables() {
  local repo="$1" tables="$2"
  python3 - "$repo/$list" "$tables" <<'PY'
import json, sys
path, tables = sys.argv[1], json.loads(sys.argv[2])
declared = json.load(open(path, encoding="utf-8"))
declared["gates"][0]["implementation"]["tables"] = tables
json.dump(declared, open(path, "w", encoding="utf-8"))
PY
}

# Runs the guard on $1 and expects $2 (pass|fail); a refusal must say $3.
expect() {
  local repo="$1" verdict="$2" says="${3:-}" name refusal
  name="${repo##*/}"
  if bash "$guard" "$repo" >/dev/null 2>"$repo.err"; then
    [ "$verdict" = pass ] || fail "accepted $name"
  else
    refusal="$(cat "$repo.err")"
    [ "$verdict" = fail ] || fail "refused $name: $refusal"
    grep -q -- "$says" "$repo.err" || fail "refused $name without saying '$says': $refusal"
  fi
}

repo="$test_root/clean"
build "$repo"
expect "$repo" pass

repo="$test_root/python-constant"
build "$repo"
printf 'MAX_SHARE = 0.5
' >>"$repo/$code"
expect "$repo" fail "MAX_SHARE = 0.5 is a bound written as a number"

repo="$test_root/python-comparison"
build "$repo"
printf 'def other(share):
    return share > 0.25
' >>"$repo/$code"
expect "$repo" fail "a comparison with 0.25"

repo="$test_root/check-module-constant"
build "$repo"
printf 'ROW_LIMIT: int = 3
' >>"$repo/$area/orchestration/dagster/synthetic_checks.py"
expect "$repo" fail "ROW_LIMIT = 3 is a bound"

repo="$test_root/rust-constant"
build "$repo"
mkdir -p "$repo/$area/crates/synthetic/src"
printf '// "synthetic_share" reads "share" and "floor"
pub const MIN_LOTS: u64 = 50;
fn f(x: f64) -> f64 { x }
' \
  >"$repo/$area/crates/synthetic/src/lib.rs"
sed -i 's#"evaluatedBy": \["platforms/foundation-platform/src/synthetic_gate.py"\]#"evaluatedBy": ["platforms/foundation-platform/src/synthetic_gate.py", "platforms/foundation-platform/crates/synthetic/src/lib.rs"]#' \
  "$repo/$list"
expect "$repo" fail "MIN_LOTS = 50 is a bound"

repo="$test_root/marked"
build "$repo"
printf '# acceptance-gates: not a gate, how many examples a failure shows.
SAMPLE_LIMIT = 5
' >>"$repo/$code"
expect "$repo" pass

repo="$test_root/no-reason"
build "$repo"
sed -i 's/"unit": "rows", "reason": "synthetic"/"unit": "rows"/' "$repo/$list"
expect "$repo" fail "argument floor has no reason"

repo="$test_root/two-operators"
build "$repo"
sed -i 's/"mustBeLessOrEqualTo": 0.5,/"mustBeLessOrEqualTo": 0.5, "mustBeGreaterThan": 0.1,/' "$repo/$list"
expect "$repo" fail "threshold share needs exactly one numeric ODCS operator"

repo="$test_root/not-odcs"
build "$repo"
sed -i 's/"severity": "error",/"severity": "error", "threshold": 0.5,/' "$repo/$list"
expect "$repo" fail "threshold is no ODCS DataQuality key"

repo="$test_root/unnamed-gate"
build "$repo"
sed -i 's/GATE = "synthetic_share"/GATE = "synthetic_" + "share"/' "$repo/$code"
expect "$repo" fail 'never names "synthetic_share"'

repo="$test_root/dead-number"
build "$repo"
sed -i 's/FLOOR = acceptance_gates.argument(GATE, "floor")/FLOOR = acceptance_gates.argument(GATE, FLOOR_NAME)/' "$repo/$code"
expect "$repo" fail 'no evaluatedBy file reads its argument "floor"'

# Rule 4: a file that reads a serving SLO by its name is held to the same rule; a concurrency is no bound.
serving() {
  local repo="$1"
  mkdir -p "$repo/$area/definitions" "$repo/$area/crates/serving/src"
  printf '{"artifacts": {"platforms/foundation-platform/config/r2-connections.contract.json": {"by_pnu_lane_rule": {"latency_p95_max_ms": 700}, "section_packs": {"cutover_gate": {"load_test": {"max_in_flight": 64}}}}}}\n' \
    >"$repo/$area/definitions/platform.definition.json"
}

repo="$test_root/serving-constant"
build "$repo"
serving "$repo"
printf 'pub const MAX_LATENCY_MS: u64 = 700;\nfn bound(rule: &Rule) -> u64 { rule.latency_p95_max_ms }\n' \
  >"$repo/$area/crates/serving/src/lib.rs"
expect "$repo" fail "MAX_LATENCY_MS = 700 is a bound written as a number; declare it in the platform definition"

repo="$test_root/serving-not-a-bound"
build "$repo"
serving "$repo"
printf 'pub const MAX_IN_FLIGHT: usize = 64;\nfn cap(test: &Load) -> usize { test.max_in_flight }\n' \
  >"$repo/$area/crates/serving/src/lib.rs"
expect "$repo" pass

bound='{"measure": "m", "mustBeLessOrEqualTo": 0.5, "unit": "share", "reason": "synthetic"}'
repo="$test_root/keyed"
build "$repo"
keyed "$repo" "\"gold.synthetic_panel\": $bound, \"share\": $bound" share
expect "$repo" pass

repo="$test_root/keyed-not-a-table"
build "$repo"
keyed "$repo" "\"gold.no_such_table\": $bound, \"share\": $bound" share
expect "$repo" fail "threshold 'gold.no_such_table' is no table"

repo="$test_root/keyed-default-missing"
build "$repo"
keyed "$repo" "\"gold.synthetic_panel\": $bound" share
expect "$repo" fail "default 'share' names no threshold"

repo="$test_root/keyed-by-file"
build "$repo"
keyed "$repo" "\"synthetic_file\": $bound, \"share\": $bound" share data_go_kr_file
expect "$repo" pass

repo="$test_root/keyed-by-file-not-a-file"
build "$repo"
keyed "$repo" "\"no_such_file\": $bound" "" data_go_kr_file
expect "$repo" fail "threshold 'no_such_file' is no data_go_kr_file"

repo="$test_root/keyed-by-unknown-kind"
build "$repo"
keyed "$repo" "\"synthetic_file\": $bound" "" region
expect "$repo" fail "keyedBy 'region' is none of"

repo="$test_root/tables-named"
build "$repo"
gate_tables "$repo" '["gold.synthetic_kind", "gold.synthetic_panel"]'
expect "$repo" pass

repo="$test_root/tables-not-a-table"
build "$repo"
gate_tables "$repo" '["gold.nowhere"]'
expect "$repo" fail "implementation.tables names 'gold.nowhere'"

repo="$test_root/tables-unsorted"
build "$repo"
gate_tables "$repo" '["gold.synthetic_panel", "gold.synthetic_kind"]'
expect "$repo" fail "a sorted list of table names"

repo="$test_root/definition-declares-a-gate"
build "$repo"
mkdir -p "$repo/$area/definitions"
printf '{"asset_checks": [{"asset": "gold-synthetic-panel", "check": "synthetic_share", "blocking": true}]}\n' \
  >"$repo/$area/definitions/synthetic.definition.json"
expect "$repo" fail "asset check synthetic_share is an acceptance gate's"

echo "acceptance-gates-come-from-the-list-self-test: ok"
