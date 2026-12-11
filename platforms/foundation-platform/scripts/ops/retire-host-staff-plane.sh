#!/usr/bin/env bash
# one-off: until the deploy's `retire-host-staff-plane` lines report `gone` for every service below; the PR after
# that deploy removes this file, its deploy step and its test.
#
# Takes the host's staff plane away (W130e): foundation-api, the two socat relays that put the host's Zitadel and
# identity-api on its loopback, and the Dawneer console with its tunnel connector. The AWS staff task serves all of
# it (config/aws-platform.contract.json staff: serving and console_cutover true since 2026-12-10, its run-now a
# ledger row a Dagster sensor reads, #2330), so the host's copies answer nobody: the console tunnel has the AWS
# connector, the map-edit gateway takes the AWS task's token, and the host's outbox has no producer left once this
# API is gone. The release no longer starts any of them (foundation-release.sh migrate runs the chain only), and
# the compose files that declared the relays and the console are gone, so compose would leave their containers
# behind as orphans; this removes them by their Compose labels.
#
# Only containers of the Compose project foundation-platform-runtime with these service labels are touched; the
# database, the chain's one-shots and every volume stay. Removing is `docker rm -f`.
#
#     retire-host-staff-plane.sh        prints one line per service; exit 0 unless docker fails
set -Eeuo pipefail

project="${RETIRE_STAFF_PLANE_PROJECT:-foundation-platform-runtime}"
status=0
for service in foundation-api identity-zitadel-loopback identity-api-loopback dawneer console-tunnel; do
  if ! ids="$(docker ps -aq --filter "label=com.docker.compose.project=${project}" \
    --filter "label=com.docker.compose.service=${service}")"; then
    echo "retire-host-staff-plane ${service}: docker could not list its containers" >&2
    status=1
    continue
  fi
  if [[ -z "${ids}" ]]; then
    echo "retire-host-staff-plane ${service}: gone"
    continue
  fi
  # shellcheck disable=SC2086 # one container id per word
  if docker rm -f ${ids} >/dev/null; then
    echo "retire-host-staff-plane ${service}: removed"
  else
    echo "retire-host-staff-plane ${service}: removal failed" >&2
    status=1
  fi
done
exit "${status}"
