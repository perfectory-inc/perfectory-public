#!/usr/bin/env bash
# Posts a unit's failure to Slack. Started by systemd as `foundation-unit-failed@<unit>.service`
# from a unit's `OnFailure=`, so a failure is reported even when the failing script never ran its
# own trap (the database backup failed every night for four weeks and nobody was told).
# Slack answers HTTP 200 with `"ok": false` on a refused post; that is a failure here, not a send.
#
#   notify-unit-failure.sh <unit>
#
# The intelligence units on ai-server name it (the platform's Alertmanager retired with the host's
# monitoring stack, so every failure is one Slack post).
set -euo pipefail

unit="${1:?usage: notify-unit-failure.sh <unit-name>}"
token_file="${FOUNDATION_SOURCE_SWEEP_SLACK_TOKEN_FILE:-/etc/foundation-platform/secrets/alertmanager-slack-bot-token}"
channel="${FOUNDATION_SOURCE_SWEEP_SLACK_CHANNEL:-#alerts}"

result="$(systemctl show -p Result --value "${unit}" 2>/dev/null || true)"
# The unit's Documentation= (its runbook), when it names one.
runbook="$(systemctl show -p Documentation --value "${unit}" 2>/dev/null || true)"
# Who acts on it: the unit file's X-Foundation-Owner= (root ADR-0445).
fragment="$(systemctl show -p FragmentPath --value "${unit}" 2>/dev/null || true)"
owner="$( { [[ -n "${fragment}" ]] && sed -n 's/^X-Foundation-Owner=//p' "${fragment}" 2>/dev/null; } | sed -n 1p || true)"
text="$(python3 - "${unit}" "${result:-unknown}" "$(hostname)" "${runbook}" "${owner}" <<'PY'
import sys
unit, result, host, runbook, owner = sys.argv[1:6]
text = f"🔴 {unit} 실패 (result={result}, host={host}) — journalctl -u {unit}"
if owner:
    text += f" — 주인: {owner}"
if runbook:
    text += f" — 런북: {runbook}"
print(text)
PY
)"

token="$(tr -d '\r\n' < "${token_file}")"
payload="$(python3 -c 'import json, sys; print(json.dumps({"channel": sys.argv[1], "text": sys.argv[2]}, ensure_ascii=False))' "${channel}" "${text}")"
response="$(curl -sS --max-time 30 -H "Authorization: Bearer ${token}" \
  -H "Content-Type: application/json; charset=utf-8" \
  -d "${payload}" https://slack.com/api/chat.postMessage)"
python3 -c 'import json, sys; sys.exit(0 if json.loads(sys.argv[1]).get("ok") is True else 1)' "${response}" || {
  printf 'slack refused the failure notice for %s\n' "${unit}" >&2
  exit 1
}
printf 'failure notice sent for %s\n' "${unit}"
