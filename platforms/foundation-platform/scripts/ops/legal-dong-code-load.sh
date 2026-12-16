#!/usr/bin/env bash
# 법정동 코드 변경의 적재·짝 맞추기 절반 (root ADR-0143, ADR-0144). lineage-stewardship-cycle.sh 가 source 하고, 자기
# 단계 앞에서 load_legal_dong_code_handoffs 를 부른다. 그 단위의 spark 자리(3)와 spark·publisher 함수, 작업 폴더를
# 그대로 쓴다. 계보는 법정동 코드 변경의 소비자이므로 바로 앞에서 적재한다.
#
# 대기 넘김(수집 작업이 쓴 pending/<표 객체>/)마다, 오래된 것부터:
#   1. 스냅숏 — 전체 표를 silver.legal_dong_code 에 쌓는다. 형식이 바뀌었거나 표가 그 표의 직전
#               code.go.kr 스냅숏보다 줄었으면 아무것도 쌓지 않고 실패한다. 성공하면 최신 스냅숏 표지를 바꾼다.
#   2. 짝     — 기록된 짝·스튜어드 짝 → 날짜·이름 규칙 → (켜졌으면) 지번 겹침 → 상위 단위 묶기로 짝을 맞춰
#               silver.legal_dong_code_change 하나에만 쌓고(ADR-0145), 그 표의 시군구 view 인 투영 파일과
#               스튜어드 목록을 바꾼다. 1 이 성공하고 2 가 실패하면 투영이 표지보다 낡아 내보내기가 거부한다.
#               지번 겹침은 폐지된 동마다 그 날짜를 감싸는 필지 판 둘(원천 계약 vworld-parcel-source-objects.json
#               의 판 중 폐지 전에 뽑은 마지막 것과 뒤에 뽑은 첫 것)로 돈다. 계약에 그 판이 없거나 표에 적재되지
#               않았으면 그 동은 판단 대기로 남고, 필요한 판을 이름으로 말한다(ADR-0148).
#               필지 번호 공식 이력(필지고유번호변동연혁, VWorld 30527)은 silver.parcel_number_change_history 가
#               행을 가졌을 때(그 넘김을 하나라도 적재했을 때) 읽는다: 짝 맞추기 기간의 공식 짝이 지번 단계보다
#               먼저 정하고, 같은 변경의 결정적 공식 근거가 추정 짝과 다르면 공식 짝이 이긴다: 이미 기록된 추정 짝은
#               supersession 행으로 물리고(지우지 않는다), 스튜어드 짝은 그대로 두고 사람에게 알린다
#               (root ADR-0329, legal_dong_report_supersessions). 표가 비었으면 그 단계는 꺼져
#               있고, 그것만 정할 수 있는 동은 판단 대기(awaiting_data)로 남는다(ADR-0144 §4). 필지 계보는 증거가
#               아니다: 계보가 이 표의 동 짝을 읽으므로, 거꾸로 읽으면 서로가 서로를 읽는다(ADR-0145 §2).
#   3. 넘김을 loaded/ 로 옮긴다.
# 스튜어드 목록과 결정은 스튜어드 DB 를 거친다(root ADR-0263): 짝 맞추기는 DB 가 내보낸 서 있는 승인
# (export-legal-dong-steward-decisions)을 읽어 다시 검사하고 쌓으며, 기록한 결정을 record-lineage-steward-folds
# 로 표시하고, 새 스튜어드 목록을 load-lineage-review-items 로 DB 에 넣는다(더니어 화면이 그 목록을 보여 준다).
# 그 앞에 필지고유번호변동연혁 수집 작업(parcel-number-change-collect.sh)이 쓴 대기 넘김을 먼저
# silver.parcel_number_change_history 에 쌓는다(파일 하나가 한 번의 적재). 새 공식 이력이 들어왔는데 법정동 표
# 넘김이 없으면 최신 스냅숏으로 짝 맞추기만 다시 돈다: 판단 대기였던 동을 이력이 정할 수 있다.
# 짝 맞추기 규칙(작업 코드·계약)이 마지막 짝 맞추기 때와 다르면(last-pairing.json 의 rules_version) 다시 맞춘다:
# 고친 규칙이 새 데이터를 기다리지 않고 배포한 날 기록에 닿는다.
# 대기 넘김이 없어도 대기 중인 스튜어드 결정(DB 의 기록 안 된 승인, 또는 아직 은퇴 전인 파일)이 있거나 DB 가
# 스튜어드 목록을 받은 적이 없으면(steward-list-published.json 없음) 최신 스냅숏으로 짝 맞추기만 돈다. 모두
# 없으면 그렇게 남기고 지나간다. 어느 단계든 실패하면 함수가 0 이 아닌 값을 돌려주고, 호출한 단위가 계보로 넘어가지 않는다.
#
# "짝 맞추기를 빚졌다"의 정본은 pairing-owed.json 하나다. 어느 넘김이든 적재하기 전에(loaded/ 로 옮기기 전에)
# 쓰고, 짝 맞추기의 쌓기와 설치가 끝난 뒤에만 지운다. 그 파일이 있으면 넘김도 결정도 없는 날에도 다시 짝을
# 맞춘다: 2026-10-06 에 30527 넘김을 loaded/ 로 옮긴 뒤 짝 맞추기가 실패했고, 다음 실행은 볼 대기 넘김이 없어
# 다시 맞추지 않았다. 짝 맞추기가 성공하면 last-pairing.json 이 남는다. 그 기록도 빚도 없는데 loaded/ 에 넘김이
# 있으면(이 파일들이 생기기 전에 적재한 호스트) 그 넘김들로 한 번 빚을 만든다.

# journal 의 줄과 실패한 실행 로그의 끝은 유닛 저널에도 간다(루트 ADR-0174).
source "$(dirname "${BASH_SOURCE[0]}")/job-journal.sh"

LEGAL_DONG_STATE_ROOT="${FOUNDATION_LEGAL_DONG_CODE_STATE_ROOT:-/var/lib/foundation-platform/legal-dong-code}"
PARCEL_NUMBER_CHANGE_STATE_ROOT="${FOUNDATION_PARCEL_NUMBER_CHANGE_STATE_ROOT:-/var/lib/foundation-platform/parcel-number-change}"
LEGAL_DONG_JOBS="${FOUNDATION_LEGAL_DONG_JOBS_DIR:-${RELEASE_ROOT:-}/infra/lakehouse/spark/jobs}"

legal_dong_install() {
  cp "$1" "$2.tmp"
  mv -f "$2.tmp" "$2"
}

# Writes the steward database's standing 법정동 approvals to $1 (root ADR-0263).
legal_dong_export_steward_decisions() {
  FOUNDATION_PLATFORM_LEGAL_DONG_STEWARD_DECISIONS_OUTPUT="$1" \
    publisher export-legal-dong-steward-decisions >> "${run_log}" 2>&1
}

# Succeeds when the steward database owes the pairing a run: it never received the steward list, or it
# holds approvals no run has recorded yet.
legal_dong_steward_database_owes_pairing() {
  [ -f "${LEGAL_DONG_STATE_ROOT}/steward-list-published.json" ] || return 0
  legal_dong_export_steward_decisions "${work}/legal-dong/steward-decisions-probe.json"
  [ "$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1], encoding="utf-8"))["decision_count"])' \
    "${work}/legal-dong/steward-decisions-probe.json")" != 0 ]
}

# What official evidence decided over a recorded pair, from the pairing summary $1 (root ADR-0329): each
# withdrawn inference is a journal line (its supersession row is the record), and a steward pair the official
# evidence contradicts — which stands, and is on the steward list with both answers — is also one Slack
# message for the people who decide it (notify_slack, from lineage-stewardship-cycle.sh).
legal_dong_report_supersessions() {
  local lines alerts
  lines="$(python3 -I - "$1" <<'PY'
import json, sys
summary = json.load(open(sys.argv[1], encoding="utf-8"))
for item in summary.get("superseded_pairs", []):
    print(f"superseded {item['old_code']}->{item['new_code']} ({item['source']}) by official "
          f"{item['kind']} {','.join(item['official_targets']) or '-'}")
for old, item in sorted(summary.get("steward_contradicted_by_official", {}).items()):
    print(f"steward-contradicted {old}->{item['steward_pair']} ({item['steward_source']}) official "
          f"{item['kind']} {','.join(item['official_targets'])}")
PY
)"
  [ -n "${lines}" ] || return 0
  while IFS= read -r line; do
    job_journal "${journal}" "legal-dong-code ${line} run=${run_id}"
  done <<< "${lines}"
  alerts="$(grep '^steward-contradicted ' <<< "${lines}" || true)"
  if [ -n "${alerts}" ] && declare -F notify_slack >/dev/null; then
    notify_slack "⚠️ 법정동 스튜어드 짝을 같은 변경의 공식 이력이 반박함 (짝은 그대로, ADR-0329 §2). 스튜어드 목록의 official_contradicts_steward 항목에서 두 답을 확인:
${alerts}"
  fi
}

# 짝 맞추기 규칙이 읽을 레이크하우스 행을 ${work}/legal-dong/pairing 에 쓴다(루트 ADR-0559): $1 스냅숏 날짜,
# $2 그 Bronze 키, $3 공식 이력을 읽으면 1. 발행기 안의 DuckDB 가 표를 읽고, 규칙(Spark 없는 Python)이 스냅숏에서
# 어느 판의 어느 동 필지가 필요한지 적으면 그만큼만 다시 내보낸다. 필지 파일은 GB 단위다: 부른 쪽이 지운다.
legal_dong_pairing_inputs() {
  local pair="${work}/legal-dong/pairing"
  mkdir -p "${pair}"
  chmod 0777 "${pair}" # 규칙은 계산 컨테이너(uid 185)에서 돌며 계획을 여기에 쓴다.
  FOUNDATION_PLATFORM_LEGAL_DONG_PAIRING_DIR="${pair}" FOUNDATION_PLATFORM_LEGAL_DONG_PAIRING_PHASE=tables \
  FOUNDATION_PLATFORM_LEGAL_DONG_PAIRING_SNAPSHOT_DATE="$1" FOUNDATION_PLATFORM_LEGAL_DONG_PAIRING_SOURCE_RECORD_ID="$2" \
  FOUNDATION_PLATFORM_LEGAL_DONG_PAIRING_OFFICIAL_HISTORY="$3" \
    publisher export-legal-dong-pairing-inputs >> "${run_log}" 2>&1 || return 1
  python3 -E -s "${LEGAL_DONG_JOBS}/legal_dong_code_change_pairs.py" parcel-requests "${pair}" >> "${run_log}" 2>&1 || return 1
  FOUNDATION_PLATFORM_LEGAL_DONG_PAIRING_DIR="${pair}" FOUNDATION_PLATFORM_LEGAL_DONG_PAIRING_PHASE=parcels \
    publisher export-legal-dong-pairing-inputs >> "${run_log}" 2>&1
}

# Pairs one snapshot: $1 snapshot date, $2 its Bronze key.
legal_dong_pair() {
  local snapshot_date="$1" table_key="$2" out="${work}/legal-dong" cout="${container_work}/legal-dong"
  local decisions=()
  legal_dong_export_steward_decisions "${out}/steward-decisions.json"
  decisions+=(--steward-decision-export "${cout}/steward-decisions.json")
  if compgen -G "${LEGAL_DONG_STATE_ROOT}/steward/pending/*.json" >/dev/null; then
    mkdir -p "${out}/steward"
    cp "${LEGAL_DONG_STATE_ROOT}"/steward/pending/*.json "${out}/steward/"
    decisions+=(--steward-decisions "${cout}/steward")
  fi
  # The official history is read once the table holds rows: one of its handoffs was loaded here.
  local official=() official_history=0 pair="${out}/pairing" status=0
  if compgen -G "${PARCEL_NUMBER_CHANGE_STATE_ROOT}/loaded/*" >/dev/null; then
    official=(--official-history-table silver.parcel_number_change_history)
    official_history=1
  fi
  local snapshot=(--snapshot-date "${snapshot_date}" --table-source-record-id "${table_key}")
  # 1. 발행기가 읽고, 2. 규칙이 계획하고(Spark 없음), 3. 발행기가 쌓고 표를 되읽고, 4. 규칙이 그 표로 출력을 쓴다.
  { legal_dong_pairing_inputs "${snapshot_date}" "${table_key}" "${official_history}" \
      && pairing_rules "${snapshot[@]}" --jibun-evidence editions ${official[@]+"${official[@]}"} \
        ${decisions[@]+"${decisions[@]}"} --inputs "${cout}/pairing"; } || status=$?
  rm -f "${pair}"/parcels-*.jsonl # 필지 파일은 그것을 읽는 규칙이 끝나면 남기지 않는다.
  [ "${status}" = 0 ] || return "${status}"
  FOUNDATION_PLATFORM_LEGAL_DONG_PAIRING_DIR="${pair}" \
    publisher append-legal-dong-code-changes >> "${run_log}" 2>&1
  python3 -E -s "${LEGAL_DONG_JOBS}/legal_dong_code_change_pairs.py" "${snapshot[@]}" --inputs "${pair}" --emit-appended \
    --projection-output "${out}/projection.json" --review-output "${out}/steward-review.json" \
    --review-handoff-output "${out}/review-handoff.json" --steward-fold-summary-output "${out}/steward-fold.json" \
    --summary-output "${out}/pairs-summary.json" >> "${run_log}" 2>&1
  rm -rf "${pair}"
  legal_dong_install "${out}/projection.json" "${LEGAL_DONG_STATE_ROOT}/sigungu-crosswalk.projection.json"
  legal_dong_install "${out}/steward-review.json" "${LEGAL_DONG_STATE_ROOT}/steward-review.json"
  legal_dong_report_supersessions "${out}/pairs-summary.json"
  # Each staged decision moves to recorded/ or rejected/, as the run judged it.
  python3 -I - "${out}/pairs-summary.json" "${LEGAL_DONG_STATE_ROOT}/steward" <<'PY'
import json, pathlib, sys
verdicts = json.load(open(sys.argv[1], encoding="utf-8")).get("steward_decisions", {})
root = pathlib.Path(sys.argv[2])
for name, verdict in verdicts.items():
    if name.startswith("db:"):  # a steward database decision; its record is the fold below
        print(f"steward decision {name}: {verdict}")
        continue
    target = root / ("recorded" if verdict == "recorded" else "rejected")
    target.mkdir(parents=True, exist_ok=True)
    (root / "pending" / name).rename(target / name)
    print(f"steward decision {name}: {verdict}")
PY
  # The database decisions the run recorded are done; the new steward list is what the steward API reads.
  if [ "$(python3 -I -c 'import json, sys; print(len(json.load(open(sys.argv[1], encoding="utf-8"))["decision_ids"]))' \
    "${out}/steward-fold.json")" != 0 ]; then
    FOUNDATION_PLATFORM_LINEAGE_STEWARD_FOLD_SUMMARY="${out}/steward-fold.json" \
      publisher record-lineage-steward-folds >> "${run_log}" 2>&1
  fi
  FOUNDATION_PLATFORM_LINEAGE_REVIEW_HANDOFF_INPUT="${out}/review-handoff.json" \
  FOUNDATION_PLATFORM_LINEAGE_REVIEW_LOAD_CONFIRM=true \
    publisher load-lineage-review-items >> "${run_log}" 2>&1
  printf '{"run": "%s", "snapshot_date": "%s"}\n' "${run_id}" "${snapshot_date}" \
    > "${LEGAL_DONG_STATE_ROOT}/steward-list-published.json"
}

# Loads every pending 필지고유번호변동연혁 handoff into silver.parcel_number_change_history, oldest first,
# and sets parcel_number_change_loaded to how many it loaded.
load_parcel_number_change_handoffs() {
  local pending="${PARCEL_NUMBER_CHANGE_STATE_ROOT}/pending" name handoff
  parcel_number_change_loaded=0
  mkdir -p "${work}/parcel-number-change" "${PARCEL_NUMBER_CHANGE_STATE_ROOT}/loaded"
  chmod 0777 "${work}/parcel-number-change"
  for handoff in $(find "${pending}" -mindepth 1 -maxdepth 1 -type d ! -name '.*' 2>/dev/null | sort); do
    name="$(basename "${handoff}")"
    cp -R "${handoff}" "${work}/parcel-number-change/${name}"
    # 공식 이력은 계약 파일의 공용 Silver 부품이 작업 parcel_number_change_history 로 쌓는다(루트 ADR-0654,
    # 발행기 안의 DuckDB): 넘김을 그 부품이 읽는 계획(plan.json)으로 옮겨 적는다 — 파일·키·제공자 갱신일·수집일.
    python3 -I - "${work}/parcel-number-change/${name}" <<'PY'
import json, pathlib, sys
root = pathlib.Path(sys.argv[1])
handoff = json.loads((root / "handoff.json").read_text(encoding="utf-8"))
objects = [{"object_key": item["object_key"], "source_slug": "vworldkr__parcel_number_change_history",
            "local_path": item["local_path"], "provider_updated_at": item["updated_at"],
            "collected_at": handoff["staged_at_utc"]} for item in handoff["objects"]]
(root / "plan.json").write_text(json.dumps({"schema_version": "foundation-platform.silver_load_objects.v1",
                                            "objects": objects}), encoding="utf-8")
PY
    FOUNDATION_PLATFORM_DATA_GO_KR_FILE_DATA_PLAN_ROOT="${work}/parcel-number-change/${name}" \
    FOUNDATION_PLATFORM_DATA_GO_KR_FILE_DATA_SILVER_JOB=parcel_number_change_history \
      publisher load-data-go-kr-file-data-silver >> "${run_log}" 2>&1
    mv "${handoff}" "${PARCEL_NUMBER_CHANGE_STATE_ROOT}/loaded/${name}"
    parcel_number_change_loaded=$((parcel_number_change_loaded + 1))
    job_journal "${journal}" "parcel-number-change loaded handoff=${name} run=${run_id}"
  done
}

# Records that a pairing is owed, before any handoff is loaded: the pending handoffs of both roots, the
# snapshot the pairing will run on, and the run that first owed it (kept while the marker stays). Once, when
# no pairing has been recorded as done but handoffs sit in loaded/, owes one for those. Journals the debt.
legal_dong_owe_pairing() {
  local since
  since="$(python3 -I - "${LEGAL_DONG_STATE_ROOT}" "${PARCEL_NUMBER_CHANGE_STATE_ROOT}" "${run_id}" <<'PY'
import datetime, json, pathlib, sys
legal, parcel, run = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2]), sys.argv[3]
marker, done = legal / "pairing-owed.json", legal / "last-pairing.json"
latest = legal / "latest-legal-dong-snapshot.json"

def handoffs(root, state):
    d = root / state
    return sorted(p.name for p in d.iterdir() if p.is_dir() and not p.name.startswith(".")) if d.is_dir() else []

owed = {"legal_dong_code": handoffs(legal, "pending"), "parcel_number_change": handoffs(parcel, "pending")}
reason = "pending handoffs"
if not any(owed.values()) and not marker.exists() and not done.exists() and latest.exists():
    owed = {"legal_dong_code": handoffs(legal, "loaded"), "parcel_number_change": handoffs(parcel, "loaded")}
    reason = "loaded handoffs with no pairing recorded after them"
if not any(owed.values()) and not marker.exists():
    sys.exit(0)
dates = [json.load(open(legal / "pending" / n / "handoff.json", encoding="utf-8"))["snapshot_date"]
         for n in owed["legal_dong_code"] if (legal / "pending" / n / "handoff.json").exists()]
if latest.exists():
    dates.append(json.load(open(latest, encoding="utf-8"))["snapshot_date"])
now = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
state = json.load(open(marker, encoding="utf-8")) if marker.exists() else {
    "owed_since_run": run, "created_at": now, "reason": reason, "handoffs": {}}
for kind, names in owed.items():
    state["handoffs"][kind] = sorted(set(state["handoffs"].get(kind, [])) | set(names))
if state.get("snapshot_date"):
    dates.append(state["snapshot_date"])
if dates:
    state["snapshot_date"] = max(dates)
tmp = marker.with_name(marker.name + ".tmp")
tmp.write_text(json.dumps(state, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
tmp.replace(marker)
print(state["owed_since_run"])
PY
)"
  if [ -n "${since}" ]; then
    job_journal "${journal}" "legal-dong-code pairing owed since ${since} run=${run_id}"
  fi
}

# Succeeds when the deployed pairing rules are not the ones the last pairing ran with (root ADR-0144): a fixed
# rule must reach the record on the day it is deployed, not wait for new data. A last pairing recorded before
# versions were recorded owes one re-pairing; a version that cannot be computed owes one too.
legal_dong_rules_changed() {
  [ -f "${LEGAL_DONG_STATE_ROOT}/last-pairing.json" ] || return 1
  local current recorded
  current="$(python3 -E -s "${LEGAL_DONG_JOBS}/legal_dong_code_change_pairs.py" rules-version 2>/dev/null)" || current=""
  recorded="$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1], encoding="utf-8")).get("rules_version", ""))'     "${LEGAL_DONG_STATE_ROOT}/last-pairing.json")"
  [ -z "${current}" ] || [ "${current}" != "${recorded}" ]
}

# The owed pairing is paid — its append and installs succeeded on snapshot $1: records that, with the rules version
# the pairing ran with (its summary), then drops the marker.
legal_dong_pairing_paid() {
  python3 -I - "${LEGAL_DONG_STATE_ROOT}" "${run_id}" "$1" "${work}/legal-dong/pairs-summary.json" <<'PY'
import datetime, json, pathlib, sys
legal = pathlib.Path(sys.argv[1])
marker = legal / "pairing-owed.json"
done = {"run": sys.argv[2], "snapshot_date": sys.argv[3],
        "at": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "rules_version": json.load(open(sys.argv[4], encoding="utf-8")).get("rules_version", "")}
if marker.exists():
    done["paid"] = json.load(open(marker, encoding="utf-8"))
tmp = legal / "last-pairing.json.tmp"
tmp.write_text(json.dumps(done, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
tmp.replace(legal / "last-pairing.json")
marker.unlink(missing_ok=True)
PY
}

# Sets legal_dong_code_wrote to 1 when it loaded or paired anything, the caller's evidence of a write.
load_legal_dong_code_handoffs() {
  local pending="${LEGAL_DONG_STATE_ROOT}/pending" loaded=0 name handoff snapshot_date table_key table_file reason
  legal_dong_code_wrote=0
  mkdir -p "${LEGAL_DONG_STATE_ROOT}"
  legal_dong_owe_pairing
  load_parcel_number_change_handoffs
  [ "${parcel_number_change_loaded}" = 0 ] || legal_dong_code_wrote=1
  mkdir -p "${work}/legal-dong" "${LEGAL_DONG_STATE_ROOT}/loaded"
  chmod 0777 "${work}/legal-dong"
  for handoff in $(find "${pending}" -mindepth 1 -maxdepth 1 -type d ! -name '.*' 2>/dev/null | sort); do
    name="$(basename "${handoff}")"
    cp -R "${handoff}" "${work}/legal-dong/${name}"
    chmod -R a+rwX "${work}/legal-dong/${name}" # 짝 맞추기의 Spark 컨테이너(uid 185)가 그 옆에 쓴다.
    read -r snapshot_date table_key table_file < <(python3 -I -c 'import json, sys
h = json.load(open(sys.argv[1] + "/handoff.json", encoding="utf-8"))
manifest = json.load(open(sys.argv[1] + "/manifest.json", encoding="utf-8"))
table = [o for o in manifest["objects"] if o["role"] == "full_table"][0]
print(h["snapshot_date"], h["table_object_key"], table["local_path"])' "${handoff}")
    # 스냅숏은 발행기 안의 DuckDB 가 쌓는다(루트 ADR-0559): Spark 를 띄우지 않는다.
    FOUNDATION_PLATFORM_LEGAL_DONG_SNAPSHOT_INPUT="${work}/legal-dong/${name}/${table_file}" \
    FOUNDATION_PLATFORM_LEGAL_DONG_SNAPSHOT_DATE="${snapshot_date}" \
    FOUNDATION_PLATFORM_LEGAL_DONG_SNAPSHOT_SOURCE_RECORD_ID="${table_key}" \
    FOUNDATION_PLATFORM_LEGAL_DONG_SNAPSHOT_SUMMARY_OUTPUT="${work}/legal-dong/${name}/snapshot-summary.json" \
    FOUNDATION_PLATFORM_LEGAL_DONG_SNAPSHOT_LATEST_MARKER_OUTPUT="${work}/legal-dong/${name}/latest-legal-dong-snapshot.json" \
      publisher load-legal-dong-code-snapshot >> "${run_log}" 2>&1
    legal_dong_install "${work}/legal-dong/${name}/latest-legal-dong-snapshot.json" \
      "${LEGAL_DONG_STATE_ROOT}/latest-legal-dong-snapshot.json"
    legal_dong_pair "${snapshot_date}" "${table_key}"
    mv "${handoff}" "${LEGAL_DONG_STATE_ROOT}/loaded/${name}"
    loaded=$((loaded + 1))
    legal_dong_code_wrote=1
    job_journal "${journal}" "legal-dong-code loaded handoff=${name} run=${run_id}"
  done
  if [ "${loaded}" != 0 ]; then
    legal_dong_pairing_paid "${snapshot_date}"
    return 0
  fi
  if [ "${parcel_number_change_loaded}" != 0 ]; then
    reason="new official history"
  elif compgen -G "${LEGAL_DONG_STATE_ROOT}/steward/pending/*.json" >/dev/null; then
    reason="steward decisions"
  elif [ -f "${LEGAL_DONG_STATE_ROOT}/pairing-owed.json" ]; then
    reason="pairing owed"
  elif legal_dong_rules_changed; then
    reason="pairing rules changed"
  elif legal_dong_steward_database_owes_pairing; then
    reason="steward database"
  else
    job_journal "${journal}" "legal-dong-code no pending handoff run=${run_id}"
    return 0
  fi
  if [ ! -f "${LEGAL_DONG_STATE_ROOT}/latest-legal-dong-snapshot.json" ]; then
    # No legal-dong table loaded yet, so nothing to pair on; the marker stays until one is.
    job_journal "${journal}" "legal-dong-code ${reason} but no legal-dong snapshot loaded yet run=${run_id}"
    return 0
  fi
  read -r snapshot_date table_key < <(python3 -I -c 'import json, sys
m = json.load(open(sys.argv[1], encoding="utf-8")); print(m["snapshot_date"], m["source_record_id"])' \
    "${LEGAL_DONG_STATE_ROOT}/latest-legal-dong-snapshot.json")
  legal_dong_pair "${snapshot_date}" "${table_key}"
  legal_dong_code_wrote=1
  legal_dong_pairing_paid "${snapshot_date}"
  job_journal "${journal}" "legal-dong-code re-paired (${reason}) on ${snapshot_date} run=${run_id}"
}
