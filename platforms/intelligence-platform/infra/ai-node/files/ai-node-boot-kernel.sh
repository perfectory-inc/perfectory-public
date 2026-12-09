#!/usr/bin/env bash
# The AI node boots only a kernel that has the installed NVIDIA driver's module (root ADR-0643, W133).
#
# Measured read-only 2026-12-09: unattended-upgrades had installed kernel 6.8.0-151 while the driver
# (nvidia-driver-595-open 595.71.05) and Ubuntu's prebuilt modules for it stayed back (a new driver removes the old
# kernels' modules, which unattended-upgrades never does), and GRUB booted the newest kernel (GRUB_DEFAULT=0). So the
# next reboot, planned or not, would have come up with no NVIDIA module. GRUB now boots its saved entry, and this
# script keeps that entry on the wanted kernel (the node contract's gpu_unit.kernel) while it has the module of the
# installed driver's version, else on the newest kernel that has it; with none it changes nothing and fails. apt runs
# it after every package change (its hook below), so no later kernel or driver can leave the default on a kernel
# without its module.
#
#   ai-node-boot-kernel.sh                  the host deploy's one-off step: install, wanting the contract's kernel
#   ai-node-boot-kernel.sh install KERNEL   this script, apt's hook and GRUB's saved default, then want KERNEL
#   ai-node-boot-kernel.sh want KERNEL      the kernel to boot, then apply
#   ai-node-boot-kernel.sh apply            set GRUB's saved entry as above and read it back
#   ai-node-boot-kernel.sh check KERNEL     exit 0 only when KERNEL is installed, in GRUB's menu, with the module
#   ai-node-boot-kernel.sh try KERNEL       check KERNEL, then boot it once (grub-reboot); the saved entry stays
#
# The node's playbook takes it over once Systems Manager runs it (W133); its copy,
# platforms/intelligence-platform/infra/ai-node/files/ai-node-boot-kernel.sh, is held equal by a test.
# Prints one line; a test points the paths at its own tree (AI_NODE_BOOT_ROOT) and its own commands (PATH).
set -Eeuo pipefail

# platforms/intelligence-platform/config/ai-node.contract.json gpu_unit.kernel (a test holds them equal): the
# deploy carries only this platform.
contract_kernel=6.8.0-124-generic

root="${AI_NODE_BOOT_ROOT:-}"
tool=/usr/local/sbin/perfectory-ai-node-boot-kernel
wanted_file="${root}/etc/perfectory-ai-node/boot-kernel"
hook_file="${root}/etc/apt/apt.conf.d/99perfectory-ai-node-boot-kernel"
grub_dropin="${root}/etc/default/grub.d/99-perfectory-ai-node-boot-kernel.cfg"
boot="${root}/boot"
grub_cfg="${boot}/grub/grub.cfg"
# shellcheck disable=SC2016 # GRUB's own variable, which grub.cfg names literally
saved_line='set default="${saved_entry}"'

say() { printf 'ai-node-boot-kernel: %s\n' "$*"; }
fail() { say "$*" >&2; exit 1; }
usage() { fail "usage: ai-node-boot-kernel.sh [install KERNEL | want KERNEL | apply | check KERNEL | try KERNEL]"; }
valid() { [[ "$1" =~ ^[0-9]+\.[0-9]+\.[0-9]+-[0-9]+-[a-z0-9]+$ ]] || fail "not a kernel release: $1"; }

# Writes the body to the path when it differs; true when it wrote.
put() {
  local path="$1" body="$2" tmp current=""
  if [[ -f "${path}" ]]; then
    current="$(cat "${path}")"
  fi
  if [[ -f "${path}" && "${current}" == "${body}" ]]; then
    return 1
  fi
  mkdir -p "$(dirname "${path}")"
  tmp="$(mktemp "$(dirname "${path}")/.$(basename "${path}").XXXXXX")"
  printf '%s\n' "${body}" >"${tmp}"
  chmod 0644 "${tmp}"
  mv -f "${tmp}" "${path}"
}

# The installed driver's version without its Debian revision (595.71.05), read from its kernel package; one or none.
driver_version() {
  local versions
  versions="$({ dpkg-query -W -f='${db:Status-Abbrev} ${Version}\n' 'nvidia-kernel-common-*' 2>/dev/null || true; } |
    awk '$1 == "ii" { sub(/-.*/, "", $2); print $2 }' | sort -u)"
  [[ -n "${versions}" && "${versions}" != *$'\n'* ]] || return 1
  printf '%s\n' "${versions}"
}

kernels_newest_first() {
  local image
  for image in "${boot}"/vmlinuz-*; do
    [[ -e "${image}" ]] && printf '%s\n' "${image##*/vmlinuz-}"
  done | sort -r -V
}

# GRUB's id for the kernel's entry under Ubuntu's "Advanced options" submenu: <submenu id>><entry id>.
entry_of() {
  local ids submenu entry
  ids="$({ grep -o -E "menuentry_id_option '[^']+'" "${grub_cfg}" 2>/dev/null || true; } | cut -d "'" -f 2)"
  submenu="$({ grep -m 1 -E '^gnulinux-advanced-' <<<"${ids}" || true; })"
  entry="$({ grep -m 1 -x -F "gnulinux-$1-advanced-${submenu#gnulinux-advanced-}" <<<"${ids}" || true; })"
  [[ -n "${submenu}" && -n "${entry}" ]] || return 1
  printf '%s>%s\n' "${submenu}" "${entry}"
}

has_module() {
  local version
  [[ -e "${boot}/vmlinuz-$1" ]] || return 1
  version="$({ modinfo -k "$1" -F version nvidia 2>/dev/null || true; } | sed -n 1p)"
  [[ "${version}" == "$2" ]] && entry_of "$1" >/dev/null
}

# GRUB's environment block names one, or none before anything set it.
grubenv() {
  local listed
  listed="$(grub-editenv "${boot}/grub/grubenv" list 2>/dev/null)" || listed=""
  sed -n "s/^$1=//p" <<<"${listed}"
}

saved_entry() {
  grubenv saved_entry
}

# GRUB boots its saved entry: a drop-in Ubuntu's grub-mkconfig reads after /etc/default/grub.
saved_default() {
  put "${grub_dropin}" "$(printf '%s\n' \
    '# Written by ai-node-boot-kernel.sh: GRUB boots its saved entry, which that script keeps on a kernel with' \
    '# the installed NVIDIA driver'"'"'s module.' \
    'GRUB_DEFAULT=saved')" || true
  if ! grep -q -F "${saved_line}" "${grub_cfg}"; then
    update-grub >/dev/null 2>&1 || fail "update-grub failed; GRUB's default is as it was"
    grep -q -F "${saved_line}" "${grub_cfg}" || fail "grub.cfg still does not boot the saved entry"
  fi
}

apply() {
  local driver want chosen="" kernel kernels entry current
  driver="$(driver_version)" || fail "no single NVIDIA driver is installed; GRUB is left as it is"
  want="$(cat "${wanted_file}" 2>/dev/null || true)"
  if [[ -n "${want}" ]] && has_module "${want}" "${driver}"; then
    chosen="${want}"
  else
    kernels="$(kernels_newest_first)"
    while read -r kernel; do
      if has_module "${kernel}" "${driver}"; then
        chosen="${kernel}"
        break
      fi
    done <<<"${kernels}"
  fi
  [[ -n "${chosen}" ]] || fail "no installed kernel has the NVIDIA ${driver} module; GRUB is left as it is"
  saved_default
  entry="$(entry_of "${chosen}")"
  current="$(saved_entry)"
  if [[ "${current}" != "${entry}" ]]; then
    grub-set-default --boot-directory="${boot}" "${entry}"
    current="$(saved_entry)"
  fi
  [[ "${current}" == "${entry}" ]] || fail "GRUB's saved entry does not read back as ${entry}"
  if [[ "${chosen}" == "${want}" ]]; then
    say "boots ${chosen} (NVIDIA ${driver}; saved_entry=${entry}, grub.cfg boots the saved entry)"
  else
    say "boots ${chosen} (NVIDIA ${driver}; saved_entry=${entry}); the wanted ${want:-kernel (none)} lacks that module"
  fi
}

want() {
  valid "$1"
  put "${wanted_file}" "$1" || true
  apply
}

install_tool() {
  local self body
  valid "$1"
  self="$(readlink -f "${BASH_SOURCE[0]}")"
  if ! cmp -s "${self}" "${root}${tool}"; then
    install -D -m 0755 "${self}" "${root}${tool}"
  fi
  body="$(printf '%s\n' \
    '// Written by ai-node-boot-kernel.sh: after every package change GRUB'"'"'s saved entry is set again.' \
    "DPkg::Post-Invoke { \"if [ -x ${tool} ]; then ${tool} apply >/dev/null || logger -p user.err -t ai-node-boot-kernel 'apply failed'; fi\"; };")"
  if put "${hook_file}" "${body}"; then
    apt-config -c "${hook_file}" dump >/dev/null || fail "apt cannot read ${hook_file}"
  fi
  want "$1"
}

check() {
  local driver
  valid "$1"
  driver="$(driver_version)" || fail "no single NVIDIA driver is installed"
  has_module "$1" "${driver}" || fail "$1 lacks the NVIDIA ${driver} module (or is not installed, or not in GRUB's menu)"
  say "$1 has the NVIDIA ${driver} module"
}

# The next boot only (grub-reboot), so a kernel that hangs or fails its check comes back on GRUB's saved entry.
try_once() {
  local entry next saved
  check "$1" >/dev/null
  saved_default
  entry="$(entry_of "$1")"
  grub-reboot --boot-directory="${boot}" "${entry}"
  next="$(grub-editenv "${boot}/grub/grubenv" list | sed -n 's/^next_entry=//p')"
  [[ "${next}" == "${entry}" ]] || fail "GRUB's next entry does not read back as ${entry}"
  saved="$(saved_entry)"
  say "boots $1 once (next_entry=${entry}), then the saved entry ${saved}"
}

case "${1:-}" in
  "") [[ $# == 0 ]] || usage; install_tool "${contract_kernel}" ;;
  install) [[ $# == 2 ]] || usage; install_tool "$2" ;;
  want) [[ $# == 2 ]] || usage; want "$2" ;;
  apply) [[ $# == 1 ]] || usage; apply ;;
  check) [[ $# == 2 ]] || usage; check "$2" ;;
  try) [[ $# == 2 ]] || usage; try_once "$2" ;;
  *) usage ;;
esac
