#!/usr/bin/env bash
# Monorepo-wide internal-link check (docs recurrence gate, Phase D) via lychee.
#
# Runs lychee's own release binary, pinned by digest in tools/lychee.env and fetched by the one
# pinned downloader (scripts/ci/fetch_pinned.py, root ADR-0197), against the root lychee.toml SSOT
# (offline: internal links only). CI, the pre-push hook and a local run execute the same path, with
# no wrapper Action and no container: the container run once printed its whole summary and then
# never returned, holding the pre-push hook for 3492 seconds, and the hook's budget has no Docker
# (W126f item 9). The check itself takes about sixteen seconds.
set -euo pipefail
cd "$(dirname "$0")/../.."

case "$(uname -s)" in
  MINGW*|MSYS*|CYGWIN*) executable=lychee.exe ;;
  *) executable=lychee ;;
esac
work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
archive="$work/lychee-archive"
python3 scripts/ci/fetch_pinned.py tool lychee --output "$archive" >&2
if [ "$executable" = lychee.exe ]; then
  python3 -c 'import sys, zipfile; zipfile.ZipFile(sys.argv[1]).extractall(sys.argv[2])' "$archive" "$work"
else
  tar -xzf "$archive" -C "$work"
fi
lychee="$(find "$work" -type f -name "$executable" -print -quit)"
if [ -z "$lychee" ]; then
  echo "lychee-docs: the pinned archive holds no ${executable}" >&2
  exit 1
fi
"$lychee" --config lychee.toml --offline --no-progress './**/*.md'
