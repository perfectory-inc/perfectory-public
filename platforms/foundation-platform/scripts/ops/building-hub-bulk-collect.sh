#!/usr/bin/env bash
# 건축HUB 대용량 파일 가운데 카탈로그가 제 작업(own_job)을 적은 끝점을 그 작업으로 받는다 — 수집만 (W109g 뿌리 전환
# PR-A G1(a), 코디네이터 2026-12-02). 인자 하나가 작업 id 다(지금은 building_register_titles_collect, 표제부).
#
#   building-hub-bulk-collect.sh <job id>
#
# collect-building-hub-bulk 가 한 번에 한다: 계획(그 작업의 끝점만, 제공자 목록의 모든 항목이 카탈로그에 덮였는지 본
# 뒤), 받기(내용 키, Bronze 가 가진 파일은 건너뛴다), 받은 원천의 ZIP 멤버 재기(bronze_object_members, 이 실행이 가진
# 쓰기 키로). 일일 순환(daily-source-sweep.sh)의 HUB 단계는 own_job 을 적지 않은 끝점만 받는다. 같은 id 의 AWS 레인이
# 곁에서 겹쳐 돈다(config/aws-platform.contract.json collect.lanes, 루트 ADR-0616 §7): 이 수집은 원장 밖의 상태가
# 없어서(state: ledger) 상태 객체를 남기지 않는다. 실패하면 0 이 아닌 값으로 끝나고 유닛의 실패 알림이 간다.
set -Eeuo pipefail
shopt -s inherit_errexit
job="${1:-}"
source "$(dirname "${BASH_SOURCE[0]}")/admitted-writer-runtime.sh" --current
source "$(dirname "${BASH_SOURCE[0]}")/database-url.sh"
source "$(dirname "${BASH_SOURCE[0]}")/job-journal.sh"

CATALOG="${RELEASE_ROOT}/docs/catalog/public-source-endpoint-catalog.v1.json"
if [ -z "${job}" ] || ! python3 -I -c '
import json, sys
endpoints = json.load(open(sys.argv[1], encoding="utf-8"))["endpoints"]
sys.exit(0 if any(e.get("group") == "building_hub_bulk" and e.get("own_job") == sys.argv[2] for e in endpoints) else 1)
' "${CATALOG}" "${job}"; then
  echo "building-hub-bulk-collect: usage: $0 <job id that a building_hub_bulk endpoint of the catalog names as its own_job>" >&2
  exit 64 # EX_USAGE
fi

# 부작용 전에 전부 확인한다(루트 ADR-0152).
required_env=(
  FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT
  FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET
  FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID
  FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY
)
missing=()
for name in "${required_env[@]}"; do
  [ -n "${!name:-}" ] || missing+=("${name}")
done
if [ "${#missing[@]}" -gt 0 ]; then
  echo "building-hub-bulk-collect (${job}): refused before any side effect: missing ${missing[*]}" >&2
  exit 78 # EX_CONFIG
fi
if [ -z "${DATABASE_URL:-}" ]; then
  DATABASE_URL="$(foundation_database_url)"
  export DATABASE_URL
fi

STATE_ROOT="${FOUNDATION_BUILDING_HUB_BULK_COLLECT_STATE_ROOT:-/var/lib/foundation-platform/building-hub-bulk-collect}"
HUB="FOUNDATION_PLATFORM_BUILDING_HUB_BULK"
journal="${STATE_ROOT}/journal.log"
run_id="$(date -u +%Y%m%dT%H%M%SZ)"
work="${STATE_ROOT}/runs/${job}-${run_id}"
mkdir -p "${work}"
run_log="${work}/run.log"
trap 'job_journal "${journal}" "building-hub-bulk-collect (${job}) FAILED at line ${LINENO} run=${run_id}" >&2; job_run_log_tail "${run_log}"' ERR

env "${HUB}_JOB=${job}" "${HUB}_OUTPUT_DIR=${work}" "${HUB}_ENDPOINT_CATALOG_PATH=${CATALOG}" "${HUB}_LIVE_WRITE=1" \
  "${HUB}_COLLECTION_CONFIRM_FULL_DOWNLOAD=1" "${PUBLISHER_BIN}" collect-building-hub-bulk >> "${run_log}" 2>&1
summary="$(grep '^building-hub-bulk-collect-json ' "${run_log}" | tail -1 || true)"
job_journal "${journal}" "building-hub-bulk-collect (${job}) ok run=${run_id} ${summary#building-hub-bulk-collect-json }"
outcome="$(grep '^foundation-job-outcome ' "${run_log}" | tail -1)"
printf '%s\n' "${outcome:-foundation-job-outcome unchanged}"
