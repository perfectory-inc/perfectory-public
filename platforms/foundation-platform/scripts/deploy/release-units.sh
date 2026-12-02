#!/usr/bin/env bash
# Sourced by foundation-release.sh (install_release_units, migrate_lakehouse), which provides release_root,
# floor_unit, floor_status, install_release_admission and prepare_deploy_steps_state: the units the release
# installs beside the job units, and what it no longer ships.
# shellcheck disable=SC2154 # release_root, floor_unit and floor_status are set by foundation-release.sh

install_lakehouse_migration_unit() {
  install -o root -g root -m 0644 -t /etc/systemd/system \
    "${release_root}/current/infra/systemd/foundation-lakehouse-migrate.service"
  install_release_admission foundation-lakehouse-migrate.service
  install -d -o foundation-platform -g foundation-platform /var/lib/foundation-platform/lakehouse-migrate
}

# What an earlier release installed and this one no longer ships goes: a unit (disabled first), its admission
# drop-in, a tmpfiles file (release_installed.py and its manifest, root's, beside the deploy steps' records; root
# ADR-0159 note 2026-12-02). The FLOOR unit stays when its config stopped its install.
prune_release_installed() {
  local keep=() steps
  [[ "${floor_status}" == 0 ]] || keep=(--keep "${floor_unit}")
  prepare_deploy_steps_state
  steps="$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["state_directory"])' \
    "${release_root}/current/config/deploy-steps.contract.json")"
  python3 -I -B "${release_root}/current/scripts/deploy/release_installed.py" prune "${release_root}/current" \
    "${steps}/release-installed.v1.json" "${keep[@]}"
}
