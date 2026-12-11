#!/usr/bin/env bash
# Bronze 원장 줄 내보내기 (root ADR-0616 A1b, A4; 코디네이터 2026-11-28). 한 원천의 원장 줄은 그 수집기와 함께 넘어간다:
# 호스트 원장이 Bronze 객체를 가진 원천마다(W136, 코디네이터 2026-12-11: 호스트가 은퇴하므로 나중에 옮기는 레인도
# 그 내보내기에서 들인다), 아직 내보낸 것이 없으면 그 원장 줄을 control/evidence/ledger_move/<날짜>-<원천>.jsonl.gz 에 만들기만으로 한 번 쓴다.
# AWS 의 배포가 그것을 원장(RDS)에 들인다(infra/aws/ledger-import.tf). 그 원천의 쓰는 쪽이 방금 돌았으면 아무것도
# 쓰지 않고 실패한다(다음 실행이 다시 본다). 내보낼 것이 남지 않으면 `unchanged`.
set -Eeuo pipefail
source "$(dirname "${BASH_SOURCE[0]}")/admitted-writer-runtime.sh" --current
source "$(dirname "${BASH_SOURCE[0]}")/database-url.sh"

if [ -z "${DATABASE_URL:-}" ]; then
  DATABASE_URL="$(foundation_database_url)"
  export DATABASE_URL
fi

out="$(mktemp)"
trap 'rm -f "${out}"' EXIT
"${PUBLISHER_BIN}" export-bronze-ledger-rows 2>&1 | tee "${out}"
grep -qE '^foundation-job-outcome (changed|unchanged)$' "${out}" \
  || { echo "bronze-ledger-export: the export printed no outcome" >&2; exit 1; }

# The ledgers that move by dump and restore follow, each once and only in its window (config/ledger-dumps.contract.json,
# W130): the identity database's ledger (owner D2 2026-12-08, root ADR-0644 2026-12-09 addendum) and the audit chain (P3).
for ledger in $(python3 -c 'import json, sys; print(" ".join(json.load(open(sys.argv[1], encoding="utf-8"))["dumps"]))' \
    "${RELEASE_ROOT}/config/ledger-dumps.contract.json"); do
  "$(dirname "${BASH_SOURCE[0]}")/ledger-dump-export.sh" "${ledger}"
done
