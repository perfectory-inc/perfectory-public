#!/usr/bin/env bash
# Proves `declared_definitions.py check` (run by verify_change.py generated, root ADR-0418) holds what it claims: the real
# definitions pass; a generated artifact committed to git, a hand edit of one in the tree, an edge
# that writes its own id (it is `<from>-to-<to>`), an id two definitions both hold, an order entry
# no definition holds, an asset check on another group's asset, and a gateway binding a bucket the
# naming registry does not declare (SSOT item 40) are refused.
set -euo pipefail
cd "$(dirname "$0")/../.."

checker="$(pwd -P)/scripts/catalog/declared_definitions.py"
definitions="platforms/foundation-platform/definitions"
platform_definitions="platforms/foundation-platform/platform/definitions"
inputs=(
  "scripts/catalog/declared_definitions.py"
  "scripts/catalog/definition.v1.schema.json"
  "scripts/catalog/render-pipeline-map.py"
  "scripts/catalog/pipeline_graph.py"
  "platforms/foundation-platform/docs/catalog/public-source-endpoint-catalog.v1.json"
  # The naming registry's consumers G1 holds to its areas (root ADR-0626 §1).
  "platforms/foundation-platform/datasets/sources/data-go-kr-onbid/data-go-kr-onbid.contract.json"
  "platforms/foundation-platform/datasets/sources/courtauction-go-kr/courtauction-go-kr.contract.json"
  "platforms/foundation-platform/config/aws-platform.contract.json"
  # The public services: each Worker's smoke and each door's health (PUBLIC_SERVICES).
  "platforms/foundation-platform/config/worker-deploys.contract.json"
  "platforms/foundation-platform/config/cdn-front-door.contract.json"
  "platforms/foundation-platform/infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json"
  "platforms/foundation-platform/config/listing.contract.json"
  # The place attributes the listing filters take (LISTING_FILTERS) and the 지목 table their chips name.
  "platforms/foundation-platform/config/filter-catalog.contract.json"
  "platforms/foundation-platform/config/land-categories.contract.json"
  # Where a runtime spells a bucket (BUCKET_SPELLINGS, SSOT item 40).
  "platforms/foundation-platform/crates/lakehouse/lakehouse-domain/src/lakehouse_registry.rs"
  "platforms/foundation-platform/config/lakekeeper-prod.contract.json"
  "platforms/foundation-platform/config/lakekeeper-canary.contract.json"
  "platforms/foundation-platform/.env.example"
  "platforms/foundation-platform/.env.local.example"
  "products/gongzzang/docs/architecture/platform-integration/lakehouse-registry-policy.v1.json"
)
wranglers=(platforms/foundation-platform/services/*/wrangler*.jsonc)
inputs+=("${wranglers[@]}")
test_root="$(mktemp -d)"
# Git Bash on Windows: one spelling of the path that bash and Python both read the same way.
if command -v cygpath >/dev/null 2>&1; then test_root="$(cygpath -m "$test_root")"; fi
cleanup() {
  case "${test_root:-}" in
    /tmp/*|/var/tmp/*|[A-Za-z]:/*) rm -rf -- "$test_root" ;;
    *) echo "FAIL declared-definitions-reproduce-artifacts-self-test: unsafe temp path" >&2 ;;
  esac
}
trap cleanup EXIT

py() { if command -v python3 >/dev/null 2>&1 && python3 -c '' >/dev/null 2>&1; then python3 "$@"; else python "$@"; fi; }

# A git repository holding the definitions and what generating reads, with one edit. The edited item
# is picked by what it is, never by name.
fixture() {
  local name="$1" edit="$2"
  local root="$test_root/$name" path
  for path in "${inputs[@]}"; do
    mkdir -p "$root/$(dirname "$path")"
    cp "$path" "$root/$path"
  done
  mkdir -p "$root/$definitions" "$root/platforms/foundation-platform/contracts/data"
  cp "$definitions"/*.json "$root/$definitions/"
  # A dataset is a folder (repo overhaul v3): its definition and the contracts it holds.
  git ls-files 'platforms/foundation-platform/datasets/*.json' | while IFS= read -r path; do
    mkdir -p "$root/$(dirname "$path")"
    cp "$path" "$root/$path"
  done
  mkdir -p "$root/$platform_definitions"
  cp "$platform_definitions"/*.json "$root/$platform_definitions/"
  # The HUB family files hold definitions of their own (root ADR-0551), and every source contract's silver_refresh
  # block gives its Silver refresh lane's prefixes (SSOT 35).
  mkdir -p "$root/platforms/foundation-platform/infra/lakehouse/contracts"
  cp platforms/foundation-platform/infra/lakehouse/contracts/*.json "$root/platforms/foundation-platform/infra/lakehouse/contracts/"
  # The generator reads the data contracts a definition names (reads_data_contracts).
  cp platforms/foundation-platform/contracts/data/*.odcs.yaml "$root/platforms/foundation-platform/contracts/data/"
  git -C "$root" init -q
  git -C "$root" -c user.name=t -c user.email=t@example.invalid add -A
  git -C "$root" -c user.name=t -c user.email=t@example.invalid commit -qm fixture
  py scripts/catalog/declared_definitions.py generate --root "$root"
  py - "$root" "$edit" <<'PY'
import json, pathlib, subprocess, sys
root, edit = pathlib.Path(sys.argv[1]), sys.argv[2]
definitions = root / "platforms/foundation-platform/definitions"
groups = sorted(p for p in definitions.glob("*.definition.json") if p.name != "platform.definition.json")
def rewrite(path, change):
    doc = json.loads(path.read_text(encoding="utf-8"))
    change(doc)
    path.write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
with_edges = next(p for p in groups if json.loads(p.read_text(encoding="utf-8")).get("dependencies"))
with_jobs = [p for p in groups if json.loads(p.read_text(encoding="utf-8")).get("aws_jobs")]
if edit == "edge-id":
    rewrite(with_edges, lambda doc: doc["dependencies"][0].update(id="written-by-hand"))
elif edit == "twice":
    job = json.loads(with_jobs[0].read_text(encoding="utf-8"))["aws_jobs"][0]
    rewrite(with_jobs[1], lambda doc: doc["aws_jobs"].append(job))
elif edit == "stale-order":
    rewrite(root / "platforms/foundation-platform/platform/definitions/platform.definition.json", lambda doc: doc["order"]["edges"].append("no_such_edge"))
elif edit == "foreign-check":
    with_assets = [p for p in groups if json.loads(p.read_text(encoding="utf-8")).get("assets")]
    node = json.loads(with_assets[0].read_text(encoding="utf-8"))["assets"][0]["id"]
    rewrite(with_assets[1], lambda doc: doc.setdefault("asset_checks", []).append(
        {"asset": node, "check": "rows_valid_per_sido", "blocking": False}))
elif edit == "undeclared-bucket":
    wrangler = next(p for p in sorted(root.glob("platforms/foundation-platform/services/*/wrangler*.jsonc"))
                    if '"bucket_name": "' in p.read_text(encoding="utf-8"))
    wrangler.write_text(wrangler.read_text(encoding="utf-8").replace('"bucket_name": "', '"bucket_name": "undeclared-', 1),
                        encoding="utf-8")
elif edit == "hand-edit":
    path = root / "platforms/foundation-platform/orchestration/jobs.v1.json"
    path.write_text(path.read_text(encoding="utf-8").replace('"aws_jobs": [', '"aws_jobs": [{"id": "written_by_hand"},', 1), encoding="utf-8")
elif edit == "tracked":
    subprocess.run(["git", "-C", str(root), "add", "-f", "platforms/foundation-platform/orchestration/jobs.v1.json"], check=True)
PY
  printf '%s' "$root"
}

fail() { echo "FAIL declared-definitions-reproduce-artifacts-self-test: $1" >&2; exit 1; }

real="$(fixture real none)"
if ! py "$checker" check --root "$real" >/dev/null 2>&1; then
  fail "the real definitions are refused"
fi
for edit in tracked hand-edit edge-id twice stale-order foreign-check undeclared-bucket; do
  edited="$(fixture "$edit" "$edit")"
  if py "$checker" check --root "$edited" >/dev/null 2>&1; then
    fail "a fixture with edit '$edit' passed"
  fi
done
echo "declared-definitions-reproduce-artifacts-self-test: ok"
