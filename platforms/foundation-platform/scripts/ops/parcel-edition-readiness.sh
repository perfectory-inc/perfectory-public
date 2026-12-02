#!/usr/bin/env bash
# Whether each cadastral edition is all there (root ADR-0291 §2, ADR-0379): measure what the host
# holds and write the readiness report the operator console shows.
#
#   parcel-edition-readiness.sh            write ${OUT}
#
# Read-only on everything it measures, and each read is the smallest that answers its stage:
#   silver     silver.parcel_boundaries' rows per edition (ADR-0316) from its `main` snapshot's manifests,
#              the publisher's `lakehouse-partitions` with the read-only key: no data file is read and no
#              engine runs (root ADR-0565; it asked Trino's `$partitions` before);
#   source     the newest provider inventory the daily edition collection kept
#              (the AWS lane vworld_parcel_edition), checked for re-uploads per edition;
#   rehearsal  the parcel tile bake's journal (parcel-tile-bake.sh), its rehearsal lines.
# What it cannot read is left out, and that stage is reported not ready: unmeasured is not ready.
# The report is replaced whole (it is a view of now, not a record); the record of what was served
# is the contract's promotions ledger.
set -euo pipefail

RELEASE_ROOT="${FOUNDATION_PLATFORM_RELEASE_ROOT:-$(cd "$(dirname "$0")/../.." && pwd -P)}"
JOBS="${RELEASE_ROOT}/infra/lakehouse/spark/jobs"
OUT="${FOUNDATION_PARCEL_EDITION_READINESS_PATH:-/var/lib/foundation-platform/parcel-editions/readiness.json}"
EDITION_STATE="${FOUNDATION_VWORLD_PARCEL_EDITION_STATE_ROOT:-/var/lib/foundation-platform/vworld-parcel-edition}"
TILE_JOURNAL="${FOUNDATION_PARCEL_TILE_BAKE_STATE_ROOT:-/var/lib/foundation-parcel-tile-bake}/journal.log"
# The console's promotion requests (foundation-api writes them, root ADR-0381); this job only reads them,
# and keeps its answers beside the report.
REQUESTS="${FOUNDATION_PLATFORM_JOB_SWITCHES_DIR:-/var/lib/foundation-jobs/switches}/promote.d"
# How long the newest edition in Silver has waited to be served, as node-exporter textfile series for
# FoundationParcelServedEditionBehind (root ADR-0490 §7): 202609 waited 37 days and nothing said so.
METRICS_DIR="${FOUNDATION_PARCEL_EDITION_METRICS_DIR:-/var/lib/foundation-jobs/metrics}"
ANSWERS="$(dirname "${OUT}")/promotions"
# Each by-PNU lane's records (by-pnu-serving-bake.sh reads.jsonl): a refused first publish of a promotion
# rolls it back (root ADR-0490 §7).
BAKE_ROOT="${FOUNDATION_BY_PNU_BAKE_STATE_ROOT:-/data/foundation-platform/by-pnu-bake}"
PY=(python3 -E -s)
# The host promotions ledger, where the contract names it (`host_promotions_ledger`, root ADR-0490 §5).
LEDGER="${VWORLD_PARCEL_PROMOTIONS_LEDGER:-$("${PY[@]}" -c 'import json, sys
print(json.load(open(sys.argv[1], encoding="utf-8"))["host_promotions_ledger"]["path"])' \
  "${RELEASE_ROOT}/infra/lakehouse/contracts/vworld-parcel-source-objects.json")}"

work="$(mktemp -d)"
trap 'rm -rf -- "${work}"' EXIT

# Root ADR-0490 §7, first: when a lane of the lockstep barrier had its first publish of the promoted edition
# refused, the edition that promotion moved from is appended to the host ledger and served again; the lanes
# rebuild only the PNUs the two editions differ in (ADR-0381 §2). The judgement below reads the rolled-back
# ledger, and the controller does not ask for the undone edition again.
mkdir -p "$(dirname "${LEDGER}")"
rolled="$("${PY[@]}" "${JOBS}/parcel_edition_readiness.py" rollback --bake-root "${BAKE_ROOT}" --ledger "${LEDGER}")"

# The rows per edition as the judgement reads them, `<source_snapshot_id>,<record_count>` per partition.
# The admitted release's publisher (admitted-writer-runtime.sh, the one beside this file) reads them in
# a subshell, so a refused admission or a failed read leaves this stage unmeasured, not the run failed.
read_partitions() (
  source "$(dirname "${BASH_SOURCE[0]}")/admitted-writer-runtime.sh" --current || exit
  exec timeout 120 "${PUBLISHER_BIN}" lakehouse-partitions
)
partitions=()
if read_partitions <<< 'silver.parcel_boundaries' > "${work}/partitions.json" 2> "${work}/partitions.err" &&
    "${PY[@]}" -c 'import json, sys
(table,) = [json.loads(line) for line in open(sys.argv[1], encoding="utf-8") if line.strip()]
for found in table["partitions"]:
    edition = found["partition"].get("source_snapshot_id")
    if edition is not None:
        print(edition, found["record_count"], sep=",")' "${work}/partitions.json" > "${work}/partitions.csv" \
      2>> "${work}/partitions.err"; then
  partitions=(--partitions "${work}/partitions.csv")
else
  echo "parcel-edition-readiness: silver not measured: $(tail -1 "${work}/partitions.err")" >&2
fi

inventory=()
newest="$(ls -1d "${EDITION_STATE}"/runs/*/ 2>/dev/null | sort | tail -1 || true)"
if [ -n "${newest}" ] && [ -f "${newest}inventory.json" ]; then
  inventory=(--inventory "${newest}inventory.json")
else
  echo "parcel-edition-readiness: source not checked: no provider inventory under ${EDITION_STATE}/runs" >&2
fi

"${PY[@]}" "${JOBS}/parcel_edition_readiness.py" evidence "${partitions[@]}" "${inventory[@]}" \
  --journal "${TILE_JOURNAL}" --output "${work}/evidence.json"
mkdir -p "$(dirname "${OUT}")"
# Partial (root ADR-0380): an edition whose inputs did not move since the last run keeps its row; the
# per-edition input digests live beside the report and are replaced after it.
if [ -f "${OUT}.inputs.json" ]; then cp -- "${OUT}.inputs.json" "${work}/inputs.json"; fi
"${PY[@]}" "${JOBS}/parcel_edition_readiness.py" readiness --evidence "${work}/evidence.json"   --previous "${OUT}" --inputs "${work}/inputs.json" --output "${work}/readiness.json" > "${work}/judged"
# The judgement asks for the newest ready edition itself (--controller, root ADR-0490 §5), once per edition and
# contract. Each request asked in the console is answered once: a ready edition's is granted and appended to the
# host promotions ledger, which serves it (root ADR-0490 §5), and the promoted contract is kept under ${ANSWERS};
# the rest are refused with the reason.
"${PY[@]}" "${JOBS}/parcel_edition_readiness.py" grant --report "${work}/readiness.json" \
  --requests "${REQUESTS}" --answers "${ANSWERS}" --controller --ledger "${LEDGER}" > "${work}/answered"
answered="$(cat "${work}/answered")"
[ -z "${answered}" ] || echo "parcel-edition-readiness: answered promotion requests ${answered} (${ANSWERS})" >&2
"${PY[@]}" -c 'import json, sys
for row in json.load(open(sys.argv[1], encoding="utf-8"))["editions"]:
    print(row["edition"], "ready" if row["ready"] else "not ready: " + row["first_failing_stage"], file=sys.stderr)' "${work}/readiness.json"
mv -f -- "${work}/readiness.json" "${OUT}"
mv -f -- "${work}/inputs.json" "${OUT}.inputs.json"
# Root ADR-0490 §5: the host ledger is copied to the ledger bucket, which CI reads (root ADR-0476). Never fails
# the judgement: the ledger here is what serves; the copy only lets a pull request be judged against it.
"${PY[@]}" "${RELEASE_ROOT}/scripts/ops/parcel-promotions-publish.py" "${LEDGER}" \
  || echo "parcel-edition-readiness: the promotions ledger was not copied to the bucket" >&2
# Never fails the judgement: an unwritten series ages, and FoundationParcelEditionReadinessSilent says so.
"${PY[@]}" "${JOBS}/parcel_edition_readiness.py" lag --report "${OUT}" --output "${METRICS_DIR}/parcel-edition-lag.prom" \
  || echo "parcel-edition-readiness: lag series not written" >&2
# The outcome (root ADR-0171): the report moved only when an edition was judged again.
judged="$(cat "${work}/judged")"
if [ -z "${judged}" ] && [ -z "${answered}" ] && [ -z "${rolled}" ]; then
  printf 'foundation-job-outcome unchanged\n'
else
  printf 'foundation-job-outcome changed judged %s answered %s rolled back %s\n' "${judged:-none}" "${answered:-none}" "${rolled:-none}"
fi
