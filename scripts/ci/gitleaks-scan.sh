#!/usr/bin/env bash
# HEAD's files, then every commit that leads to HEAD, under .gitleaks.toml. CI checks out the whole history. Both are
# needed: the history scan reads diffs, and git shows none for a merge commit, so what a merge itself added is only in
# the files. A push does not read the other branches (gitleaks' own default): one branch's commit made main red. The
# nightly run reads them all: a branch outside `w/**` has no run of its own.
set -euo pipefail
cd "$(dirname "$0")/../.."
config="$PWD/.gitleaks.toml"
python3 scripts/ci/aqua.py install gitleaks >&2
gitleaks="$(python3 scripts/ci/aqua.py which gitleaks)"
tree="$(mktemp -d)"
trap 'rm -rf -- "$tree"' EXIT
git archive HEAD | tar -x -C "$tree"
(cd "$tree" && "$gitleaks" dir . --config "$config" --redact -v)
commits=HEAD
if [ "${GITHUB_EVENT_NAME:-}" = schedule ]; then commits=--all; fi
"$gitleaks" git . --config "$config" --log-opts="--full-history $commits" --redact -v
