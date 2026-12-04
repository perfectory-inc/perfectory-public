#!/usr/bin/env bash
set -euo pipefail

: "${BATCH_ID:?set BATCH_ID}"

output_root="${PROVIDER_ACQUISITION_OUTPUT_ROOT:-/work/staging}"
# The agent's container says here when the agent listens (the contract's files.task.agent.ready_file, W123o).
agent_ready_file="${RAON_AGENT_READY_FILE:-/run/raon-agent/agent.out}"

mkdir -p "${output_root}"

if [[ -n "${PROVIDER_ACQUISITION_SELECTION_JSON_BASE64:-}" ]]; then
  selection_json_path="${output_root}/selection.json"
  printf '%s' "${PROVIDER_ACQUISITION_SELECTION_JSON_BASE64}" | base64 -d > "${selection_json_path}"
elif [[ -n "${PROVIDER_ACQUISITION_SELECTION_JSON_INLINE:-}" ]]; then
  selection_json_path="${output_root}/selection.json"
  printf '%s' "${PROVIDER_ACQUISITION_SELECTION_JSON_INLINE}" > "${selection_json_path}"
elif [[ -n "${PROVIDER_ACQUISITION_SELECTION_JSON:-}" ]]; then
  selection_json_path="${PROVIDER_ACQUISITION_SELECTION_JSON}"
else
  echo "set PROVIDER_ACQUISITION_SELECTION_JSON_BASE64, PROVIDER_ACQUISITION_SELECTION_JSON, or PROVIDER_ACQUISITION_SELECTION_JSON_INLINE" >&2
  exit 21
fi

# The image carries no Rust; the run mounts the admitted release's publisher here (root ADR-0170).
if [[ ! -x /usr/local/bin/foundation-outbox-publisher ]]; then
  echo "foundation-outbox-publisher is not mounted at /usr/local/bin/foundation-outbox-publisher" >&2
  exit 22
fi

# The vendor's agent runs in a container of its own (raon-agent-entrypoint.sh, W123o), with its own user and PID
# namespace, so it reaches nothing of this batch's environment: not the database URL, the lane's writer pair or the
# task role's credential URI. It says when it listens ("[AGENT] Opened http port. : <port>"): wait for that line, not
# a fixed time (W123h). The headless browser below reaches it on the task's localhost.
agent_ready=0
for _ in $(seq 1 "$(( ${RAON_AGENT_BOOT_TIMEOUT_SECONDS:-60} * 5 ))"); do
  if grep -q "Opened http port" "${agent_ready_file}" 2>/dev/null; then agent_ready=1; break; fi
  sleep 0.2
done
if [[ "${agent_ready}" != 1 ]]; then
  echo "the RAON agent did not open its port (${agent_ready_file})" >&2
  exit 23
fi

args=(
  -m foundation_provider_acquisition.raon_batch
  --selection "${selection_json_path}"
  --batch-id "${BATCH_ID}"
  --output-root "${output_root}"
  --rust-binary /usr/local/bin/foundation-outbox-publisher
)

if [[ -n "${PROVIDER_ACQUISITION_ENV_FILE:-}" ]]; then
  args+=(--env-file "${PROVIDER_ACQUISITION_ENV_FILE}")
fi

if [[ -n "${PROVIDER_ACQUISITION_SOURCE_SLUGS:-}" ]]; then
  IFS=',' read -r -a source_slugs <<< "${PROVIDER_ACQUISITION_SOURCE_SLUGS}"
  for source_slug in "${source_slugs[@]}"; do
    if [[ -n "${source_slug}" ]]; then
      args+=(--source-slug "${source_slug}")
    fi
  done
fi

if [[ -n "${PROVIDER_ACQUISITION_PROVIDER_FILE_IDS:-}" ]]; then
  IFS=',' read -r -a provider_file_ids <<< "${PROVIDER_ACQUISITION_PROVIDER_FILE_IDS}"
  for provider_file_id in "${provider_file_ids[@]}"; do
    if [[ -n "${provider_file_id}" ]]; then
      args+=(--provider-file-id "${provider_file_id}")
    fi
  done
fi

if [[ -n "${PROVIDER_ACQUISITION_LIMIT:-}" ]]; then
  args+=(--limit "${PROVIDER_ACQUISITION_LIMIT}")
fi

if [[ -n "${PROVIDER_ACQUISITION_SHARD_INDEX:-}" ]]; then
  args+=(--shard-index "${PROVIDER_ACQUISITION_SHARD_INDEX}")
fi

if [[ -n "${PROVIDER_ACQUISITION_SHARD_COUNT:-}" ]]; then
  args+=(--shard-count "${PROVIDER_ACQUISITION_SHARD_COUNT}")
fi

if [[ "${PROVIDER_ACQUISITION_HEADLESS:-1}" != "1" ]]; then
  args+=(--headed)
fi

if [[ "${PROVIDER_ACQUISITION_USE_VWORLD_LOGIN:-1}" != "1" ]]; then
  args+=(--no-vworld-login)
fi

python "${args[@]}"
