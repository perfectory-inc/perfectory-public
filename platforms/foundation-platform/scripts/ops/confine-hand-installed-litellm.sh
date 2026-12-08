#!/usr/bin/env bash
# one-off: until the deploy's `confine-hand-installed-litellm` line says `confined`; the PR that replaces the
# hand-installed gateway with the managed one (W133 B2, orca-coord/w133-ai-node-design.md: LiteLLM behind the
# tunnel, a key per caller) removes this file, its deploy step, its test and the drop-in it wrote.
#
# The LiteLLM gateway on ai-server was installed by hand (/etc/systemd/system/litellm.service, a venv under
# /opt/litellm) and listens on 0.0.0.0:4000 with no master key, so anyone on the LAN could call the local models
# (measured read-only 2026-12-09, W133: `ss -ltn` shows 0.0.0.0:4000, the config has no master_key, and every
# request in its journal for seven days came from 127.0.0.1). This binds it to loopback without editing the hand
# file: a root drop-in resets ExecStart to the same command with --host 127.0.0.1, then the running service is
# restarted and the listener checked.
#
# Changed only while the unit is still that one: its ExecStart is the measured command. Otherwise it is left and
# the line says why. A restart waits for a deploy with no established connection on :4000, so a chat in flight is
# not cut; the step is recorded only once it says `confined` or `gone`, so a later deploy asks again.
#
#     confine-hand-installed-litellm.sh    prints one line; exit 0 unless the gateway still listens beyond
#                                          loopback, or a write or the restart fails
set -Eeuo pipefail

UNIT=litellm.service
# The hand-made unit and where its drop-in goes (a test points these at its own copies).
UNIT_FILE="${CONFINE_LITELLM_UNIT_FILE:-/etc/systemd/system/${UNIT}}"
DROPIN_DIR="${CONFINE_LITELLM_DROPIN_DIR:-/etc/systemd/system/${UNIT}.d}"
WAIT_SECONDS="${CONFINE_LITELLM_WAIT_SECONDS:-120}"
PORT=4000
MEASURED="/opt/litellm/venv/bin/litellm --config /etc/litellm/config.yaml --host 0.0.0.0 --port ${PORT}"
CONFINED="${MEASURED/--host 0.0.0.0/--host 127.0.0.1}"
DROPIN="${DROPIN_DIR}/10-loopback.conf"
say() { echo "confine-hand-installed-litellm: $*"; }

if [[ ! -e "${UNIT_FILE}" ]]; then
  say "gone"
  exit 0
fi
exec_start="$(sed -n 's/^ExecStart=//p' "${UNIT_FILE}")"
if [[ "${exec_start}" != "${MEASURED}" ]]; then
  say "kept, its ExecStart is not the measured one: ${exec_start}"
  exit 0
fi

body="$(printf '%s\n' \
  '# Written by the deploy (scripts/ops/confine-hand-installed-litellm.sh): loopback only, the hand unit is untouched.' \
  '[Service]' 'ExecStart=' "ExecStart=${CONFINED}")"
current=""
if [[ -f "${DROPIN}" ]]; then
  current="$(cat "${DROPIN}")"
fi
if [[ "${current}" != "${body}" ]]; then
  mkdir -p "${DROPIN_DIR}"
  tmp="$(mktemp "${DROPIN_DIR}/.10-loopback.conf.XXXXXX")"
  printf '%s\n' "${body}" >"${tmp}"
  chmod 0644 "${tmp}"
  mv -f "${tmp}" "${DROPIN}"
fi
systemctl daemon-reload

# Sets \`listening\` (every address on :PORT, one per line), \`wide\` (those that are not loopback) and \`open\`
# (the processes still running the open command: one that has not bound yet would otherwise read as confined).
read_listeners() {
  listening="$(ss -Hltn "( sport = :${PORT} )" | awk '{print $4}')"
  wide="$(grep -v -x -F "127.0.0.1:${PORT}" <<<"${listening}" || true)"
  open="$(pgrep -f -- "${MEASURED#/opt/litellm/venv/bin/}" || true)"
}

read_listeners
# Nothing on the port and no process of the open command: the service is not running, and it starts with the
# drop-in when it does (try-restart below starts nothing either; whether a unit runs is not this script's
# question, test_job_units).
if [[ -z "${listening}" && -z "${open}" ]]; then
  say "confined (the drop-in is in place; nothing listens on :${PORT})"
  exit 0
fi
if [[ -z "${wide}" && -z "${open}" ]]; then
  say "confined (listens on 127.0.0.1:${PORT} only)"
  exit 0
fi
connections="$(ss -Htn state established "( sport = :${PORT} )" | wc -l)"
if [[ "${connections}" != 0 ]]; then
  say "waiting, ${connections} established connection(s) on :${PORT}; the next deploy restarts it"
  exit 0
fi
systemctl try-restart "${UNIT}"
for ((second = 0; second < WAIT_SECONDS; second++)); do
  read_listeners
  if [[ -n "${listening}" ]]; then
    break
  fi
  sleep 1
done
read_listeners
if [[ -n "${wide}" ]]; then
  say "failed, it still listens on ${wide//$'\n'/ }" >&2
  exit 1
fi
if [[ -n "${open}" ]]; then
  say "failed, a process still runs the open command: ${open//$'\n'/ }" >&2
  exit 1
fi
if [[ -z "${listening}" ]]; then
  say "failed, nothing listens on :${PORT} ${WAIT_SECONDS} s after the restart" >&2
  exit 1
fi
say "confined (restarted, listens on 127.0.0.1:${PORT} only)"
