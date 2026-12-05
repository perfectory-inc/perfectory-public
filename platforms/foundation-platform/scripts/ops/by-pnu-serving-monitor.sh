#!/usr/bin/env bash
# The hourly synthetic read of a live by-PNU hostname (root ADR-0151 Revision, ADR-0160, contract
# <lane>_by_pnu_gateway.section_packs.monitor); run by foundation-by-pnu-serving-monitor@<lane>.service.
#
#   by-pnu-serving-monitor.sh <building|parcel|a by_pnu_lanes lane>
#
# Reads monitor.pnus PNUs the lane serves, half drawn anew each run from its newest patches and the
# rest from its gate sample (FOUNDATION_PLATFORM_<LANE>_BY_PNU_SERVING_MONITOR_SAMPLE_PATH, the
# equality evidence on this host; root ADR-0448), from the live hostname and holds
# each to the document the lane serves and, while they exist, to the object document (a pack-only
# lane of the contract's by_pnu_lanes has none, root ADR-0190). It reads only; its one write is the gate
# sample's copy in R2 for the Worker deploys (below, root ADR-0637). A breach exits non-zero,
# and the unit's OnFailure reports it to Slack.
set -euo pipefail
LANE="${1:-}"
source "$(dirname "${BASH_SOURCE[0]}")/by-pnu-lane-index.sh"
by_pnu_lane_known "${LANE}" \
  || { echo "usage: by-pnu-serving-monitor.sh <building|parcel|a by_pnu_lanes lane>" >&2; exit 64; }
PREFIX="$(by_pnu_lane_env_prefix "${LANE}")"
source "$(dirname "${BASH_SOURCE[0]}")/admitted-writer-runtime.sh" --current
export "${PREFIX}_OUTPUT_STORAGE_DRIVER=r2"

# Root ADR-0306: the served manifest's age and the budget it is held to, as node-exporter textfile
# series, so FoundationByPnuServingStale says in Slack that users see old data, lane by lane, and
# reminds every four hours. A failed unit alone said only "serving-monitor 실패": 2026-10-28..11-05
# the 공매 lane served a pre-photo manifest for 191 hours among some thirty open notices.
METRICS_DIR="${FOUNDATION_BY_PNU_SERVING_MONITOR_METRICS_DIR:-/var/lib/foundation-jobs/metrics}"
# A caller's report path is kept: the Worker deploy and the rollback rehearsal read the report it
# names, and replacing it with a temporary file made every Worker deploy fail on "wrote no report"
# from #1101 on (2026-11-06..07, incident W21).
report_var="${PREFIX}_MONITOR_REPORT_PATH"
report="${!report_var:-}"
if [[ -z "${report}" ]]; then
  report="$(mktemp)"
  trap 'rm -f "${report}"' EXIT
  export "${report_var}=${report}"
fi
rc=0
"${PUBLISHER_BIN}" "monitor-${LANE}-by-pnu-serving" || rc=$?
python3 -I -B "$(dirname "${BASH_SOURCE[0]}")/serving_freshness_metrics.py" "${report}" "${LANE}" "${METRICS_DIR}" \
  || echo "by-pnu-serving-monitor ${LANE}: freshness metrics not written" >&2 # never fails the monitor

# Root ADR-0637 (W123 P4c): the Worker deploys run in GitHub Actions, and their edge probe reads each lane's
# gate sample from R2 (vend alias by-pnu-smoke, read-only on GATE_SAMPLE_PREFIX), because the sample is on
# this host only and no PNU enters the repository (ADR-0448 §5). This hourly run of a cut-over lane always
# holds the lane's current sample, so it copies it there: a new key <UTC time>-<sha256 12>.json (newest by
# name, never overwritten) only when the newest one holds another sample. It never fails the monitor; the
# next run copies what this one could not.
GATE_SAMPLE_PREFIX="control/by-pnu-gate-sample/${LANE}/"
# The pinned reference tools/technology-versions.contract.json lists.
GATE_SAMPLE_AWS_IMAGE="amazon/aws-cli:2.43.3@sha256:60216609894490414bd7b7e59738bd5fccbc885d131dd2d862c704766307c25d"
gate_sample_s3() {
  # --memory 512m: amazon/aws-cli 2.17.0 measured on ai-server 2026-10-18 (cgroup v2): anonymous memory peaked at 133 MiB over `s3 cp` of 1 GiB up and down (file and stdin/stdout).
  # No bind mount: the unit's /tmp is private (PrivateTmp=), so the body goes through stdin, and the
  # container writes no file of ours, so it runs as nobody.
  # These comments stay above the assignments: a comment line after them ends the command there, and
  # docker then starts without the keys (2026-11-13, "Unable to locate credentials").
  AWS_ACCESS_KEY_ID="${FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID}" \
  AWS_SECRET_ACCESS_KEY="${FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY}" \
  docker run --rm -i --memory 512m --user 65534:65534 -e HOME=/tmp -e AWS_ACCESS_KEY_ID -e AWS_SECRET_ACCESS_KEY -e AWS_DEFAULT_REGION=auto \
    "${GATE_SAMPLE_AWS_IMAGE}" --endpoint-url "${FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT}" "$@"
}
publish_gate_sample() {
  local sample_var="${PREFIX}_MONITOR_SAMPLE_PATH" body digest newest key
  local sample="${!sample_var:-}"
  [[ -s "${sample}" && -n "${FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID:-}" ]] || return 0
  # Only the sample, in a fixed spelling: the equality evidence around it is the bake's, not the deploy's.
  body="$(python3 -I -c 'import json, sys
print(json.dumps({"sample": json.load(open(sys.argv[1], encoding="utf-8"))["sample"]}, sort_keys=True, separators=(",", ":")))' \
    "${sample}")" || return 1
  digest="$(printf '%s' "${body}" | sha256sum | cut -c1-12)"
  newest="$(gate_sample_s3 s3api list-objects-v2 --bucket "${FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET}" \
    --prefix "${GATE_SAMPLE_PREFIX}" --query 'Contents[].Key' --output text </dev/null | tr '\t' '\n' | { grep -v '^None$' || true; } | sort | tail -n 1)" \
    || return 1
  [[ "${newest}" != *"-${digest}.json" ]] || return 0
  key="${GATE_SAMPLE_PREFIX}$(date -u +%Y%m%dT%H%M%SZ)-${digest}.json"
  printf '%s' "${body}" | gate_sample_s3 s3 cp --only-show-errors --content-type application/json - \
    "s3://${FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET}/${key}" || return 1
  echo "by-pnu-serving-monitor ${LANE}: gate sample written to ${key}"
}
publish_gate_sample || echo "by-pnu-serving-monitor ${LANE}: gate sample not copied to R2 (the next run copies it)" >&2
exit "${rc}"
