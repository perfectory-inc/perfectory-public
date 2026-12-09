#!/usr/bin/env bash
# The check at the first boot after the AI node's GPU unit moved (contract gpu_unit, root ADR-0643, W133; the
# coordinator's decision of 2026-12-09). The playbook installs the new kernel and driver, boots the new kernel once
# (grub-reboot: GRUB's saved entry stays the fallback kernel), writes what to check to the file below and reboots;
# perfectory-ai-node-gpu-check.service runs this at that boot. It reads the file once and removes it, so a failure
# never loops:
#   - the new kernel did not come up (it hung, and the next boot was the saved one): the move is refused;
#   - nvidia-smi does not read the driver's version: the move is refused and the node reboots into the fallback;
#   - otherwise GRUB boots the new kernel from now on (perfectory-ai-node-boot-kernel want), then every service of the
#     contract must not have failed and no container may be unhealthy or restarting within the wait; a failure there
#     fails the check (the unit, so the journal and syslog say it) but keeps the kernel, whose GPU works.
# A refused move leaves a file the playbook reads: it does not try the same kernel and driver again until the
# contract changes. A test points the paths at its own tree (AI_NODE_GPU_CHECK_ROOT) and its commands (PATH).
#
#     ai-node-gpu-check.sh    prints what it found; exit 0 when there was nothing to check or everything passed
set -Eeuo pipefail

root="${AI_NODE_GPU_CHECK_ROOT:-}"
state="${root}/var/lib/perfectory-ai-node"
trying="${state}/gpu-unit-trying"
tries="${AI_NODE_GPU_CHECK_TRIES:-12}"
wait_seconds="${AI_NODE_GPU_CHECK_WAIT_SECONDS:-600}"
boot_kernel="${AI_NODE_GPU_CHECK_BOOT_KERNEL:-/usr/local/sbin/perfectory-ai-node-boot-kernel}"

say() { printf 'ai-node-gpu-check: %s\n' "$*"; }

if [[ ! -f "${trying}" ]]; then
  say "nothing to check"
  exit 0
fi
# Line 1: the new kernel, the driver's version (595.71.05) and the fallback kernel; then one service per line.
{
  read -r kernel driver fallback
  mapfile -t services
} <"${trying}"
rm -f -- "${trying}"
[[ -n "${kernel}" && -n "${driver}" && -n "${fallback}" ]] || { say "unreadable ${trying}" >&2; exit 1; }

refuse() {
  printf '%s\n' "$*" >"${state}/gpu-unit-refused-${kernel}-${driver}"
  say "refused the move to ${kernel} with NVIDIA ${driver}: $*" >&2
}

running="$(uname -r)"
if [[ "${running}" != "${kernel}" ]]; then
  refuse "this boot is ${running}, not ${kernel} (it did not come up; GRUB booted its saved entry)"
  exit 1
fi

gpu=""
for ((try = 1; try <= tries; try++)); do
  gpu="$({ nvidia-smi --query-gpu=driver_version --format=csv,noheader 2>/dev/null || true; } | sed -n 1p)"
  [[ "${gpu}" == "${driver}" ]] && break
  ((try == tries)) || sleep 5
done
if [[ "${gpu}" != "${driver}" ]]; then
  refuse "nvidia-smi read '${gpu:-nothing}' on ${kernel}"
  say "rebooting into GRUB's saved entry, ${fallback}" >&2
  systemctl reboot
  exit 1
fi
"${boot_kernel}" want "${kernel}"
say "NVIDIA ${driver} on ${kernel}; GRUB boots it from now on"

deadline=$((SECONDS + wait_seconds))
while :; do
  bad=()
  for unit in "${services[@]}"; do
    [[ -n "${unit}" ]] || continue
    if systemctl is-failed --quiet "${unit}"; then
      bad+=("${unit} failed")
    fi
  done
  if unhealthy="$(docker ps --filter health=unhealthy --filter health=starting --format '{{.Names}}')" &&
    restarting="$(docker ps --filter status=restarting --format '{{.Names}}')"; then
    while read -r name; do
      [[ -n "${name}" ]] && bad+=("container ${name} not healthy")
    done <<<"${unhealthy}"$'\n'"${restarting}"
  else
    bad+=("docker ps failed")
  fi
  if ((${#bad[@]} == 0)) || ((SECONDS >= deadline)); then
    break
  fi
  sleep 10
done
if ((${#bad[@]} > 0)); then
  say "after ${wait_seconds} s: $(IFS=';'; printf '%s' "${bad[*]}")" >&2
  exit 1
fi
say "services and containers healthy"
