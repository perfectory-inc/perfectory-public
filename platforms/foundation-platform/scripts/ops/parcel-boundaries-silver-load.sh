#!/usr/bin/env bash
# 연속지적도 필지 경계의 Silver 적재 (root ADR-0148, ADR-0631). 등록된 작업 parcel_boundaries_silver 가 판 수집이 판을
# 받아들였다고 알리면, 그리고 일정마다 돌린다. Spark 는 쓰지 않는다. 이 작업은 AWS 레인으로 돈다(root ADR-0635):
# 호스트는 host_scope collection 이라 Silver 작업을 돌리지 않는다. 이 스크립트는 호스트로 되돌릴 때의 길이다.
#
# 발행기의 run-parcel-boundaries-silver 하나가 레인과 같은 일을 한다: 판은 원천 계약(vworld-parcel-source-objects.json)과
# 판 수집이 받아들인 항목이 정하고, 표에 행이 없는 (판, 시도)마다 그 시도의 ZIP(계약의 load_granularity)을 범위 요청으로
# 읽어 바꾸고(발행기 안의 DuckDB), 손으로 돌리던 Spark 단계의 검사를 거쳐 시도마다 Iceberg 커밋 하나로 붙인다.
# 쌓을 것이 없으면 `unchanged`.
#
# 실패하면 커밋하지 못한 시도는 표에 행이 없어 다음 실행이 다시 한다. 작업 폴더는 성공하든 실패하든 지운다.
set -Eeuo pipefail
shopt -s inherit_errexit
source "$(dirname "${BASH_SOURCE[0]}")/admitted-writer-runtime.sh" --current
source "$(dirname "${BASH_SOURCE[0]}")/job-journal.sh"

STATE_ROOT="${FOUNDATION_PARCEL_BOUNDARIES_SILVER_STATE_ROOT:-/var/lib/foundation-platform/parcel-boundaries-silver}"
journal="${STATE_ROOT}/journal.log"
run_id="$(date -u +%Y%m%dT%H%M%SZ)"
work="${STATE_ROOT}/runs/${run_id}"
mkdir -p "${work}"
run_log="${STATE_ROOT}/runs/${run_id}.log"
trap 'job_journal "${journal}" "parcel boundaries silver load FAILED at line ${LINENO} run=${run_id}" >&2; job_run_log_tail "${run_log}"' ERR
trap 'rm -rf "${work}"' EXIT

lakehouse_run_log "${run_log}"
FOUNDATION_PLATFORM_PARCEL_BOUNDARIES_SILVER_OUTPUT_DIR="${work}" \
  "${PUBLISHER_BIN}" run-parcel-boundaries-silver >> "${run_log}" 2>&1

outcome="$(grep '^foundation-job-outcome ' "${run_log}" | tail -1)"
summary="$(grep '^parcel-boundaries-silver-summary-json ' "${run_log}" | tail -1 || true)"
job_journal "${journal}" "parcel boundaries silver load ok run=${run_id} ${outcome#foundation-job-outcome } ${summary}"
printf '%s\n' "${outcome}"
