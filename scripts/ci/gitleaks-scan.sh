#!/usr/bin/env bash
# Every commit of the repository, HEAD's files with them, under .gitleaks.toml. CI checks out the whole history.
set -euo pipefail
cd "$(dirname "$0")/../.."
python3 scripts/ci/aqua.py install gitleaks >&2
exec "$(python3 scripts/ci/aqua.py which gitleaks)" git . --config .gitleaks.toml --redact -v
