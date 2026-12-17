#!/usr/bin/env bash
# Fixture for tools/semgrep/rules/batch-containers.yml (`opengrep scan --test`). Not run.

# ruleid: host-jobs-remove-no-container-by-a-fixed-name
docker rm -f foundation-platform-batch-check || true
# ruleid: host-jobs-remove-no-container-by-a-fixed-name
docker container rm foundation-platform-batch-check
# ok: host-jobs-remove-no-container-by-a-fixed-name
docker rm -f "${container_id}"

# ruleid: host-jobs-start-no-container-under-a-fixed-name
docker run --rm --name parcel-forest-ledger image:local
# ruleid: host-jobs-start-no-container-under-a-fixed-name
docker create --name=parcel-forest-ledger image:local
# ok: host-jobs-start-no-container-under-a-fixed-name
docker run --rm --name "parcel-forest-ledger-${RUN_ID}" --memory 2g image:local
# ok: host-jobs-start-no-container-under-a-fixed-name
wrangler versions deploy "$1@100%" --name "${WORKER}" --yes
