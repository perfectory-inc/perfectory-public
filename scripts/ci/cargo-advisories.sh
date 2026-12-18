#!/usr/bin/env bash
# Daily RUSTSEC check of every Cargo workspace on main (root ADR-0271). Each refused advisory is an
# `advisory` annotation, which scripts/ci/security_alerts.py carries to Slack (root ADR-0278).
# Prevents: a new advisory or yank reaching main without a commit and being found by an unrelated
# pull request hours later (2026-10-16/17, zip twice).
#
#   check <summary.md> [workspace-dir...]
#       cargo-deny check advisories in each workspace (default: every directory that holds a tracked Cargo.lock)
#       under the root deny.toml, which cargo-deny finds walking up (SSOT item 13); writes a markdown summary;
#       exits 1 when any workspace refuses, or, checking every workspace, when an ignore of the root deny.toml is
#       one no workspace encounters (each run only warns: one workspace's ignore is another's unused one).
#   stale <workspaces> <not-detected>
#       the ids all <workspaces> runs listed in <not-detected> (one id a line per run).
set -euo pipefail

fail() {
  echo "FAIL cargo-advisories: $*" >&2
  exit 1
}

check() {
  [ "$#" -ge 1 ] || fail "usage: check <summary.md> [workspace-dir...]"
  local summary="$1" dir log refused=0 every=0
  shift
  local dirs=("$@")
  if [ "${#dirs[@]}" -eq 0 ]; then
    local locks
    locks=$(git ls-files '*Cargo.lock')
    mapfile -t dirs < <(printf '%s' "$locks" | xargs -r -n1 dirname | sort -u || true)
    every=1
  fi
  # The ignores each workspace did not encounter, one id a line per workspace.
  local unused
  unused="$(mktemp)"
  [ "${#dirs[@]}" -gt 0 ] || fail "no Cargo workspace to check"
  command -v cargo-deny >/dev/null || fail "cargo-deny is not on PATH (cargo xtask ci install-cargo-deny)"
  log="$(mktemp)"
  : >"$summary"
  for dir in "${dirs[@]}"; do
    [ -f "$dir/Cargo.lock" ] || fail "$dir has no Cargo.lock"
    local status=0
    cargo-deny --locked --manifest-path "$dir/Cargo.toml" check --hide-inclusion-graph advisories >"$log" 2>&1 || status=$?
    not_detected "$log" >>"$unused"
    if [ "$status" -eq 0 ]; then
      echo "ok $dir"
      continue
    fi
    refused=1
    echo "REFUSED $dir" >&2
    cat "$log" >&2
    # In a GitHub run each advisory it names is also an `advisory` annotation, which
    # scripts/ci/security_alerts.py reads from the daily run on main for #alerts (root ADR-0278):
    # `<advisory id> cargo:<workspace>`, a yanked crate as `yanked:<crate>`.
    if [ "${GITHUB_ACTIONS:-}" = true ]; then
      {
        grep -oE 'ID: (RUSTSEC|GHSA)-[A-Za-z0-9-]+' "$log" | cut -d' ' -f2 || true
        grep -oE 'cargo update -p [A-Za-z0-9_-]+' "$log" | awk '{ print "yanked:" $4 }' || true
      } | sort -u | while read -r advisory; do
        printf '::error title=advisory::%s cargo:%s\n' "$advisory" "$dir"
      done
    fi
    {
      printf '### `%s`\n\n```\n' "$dir"
      # The finding lines; a run that stopped before any finding (fetch, metadata) keeps its tail.
      grep -E '^(error|warning)\[|ID: |Advisory: ' "$log" || tail -n 20 "$log"
      printf '```\n\n'
    } >>"$summary"
  done
  rm -f -- "$log"
  if [ "$every" -eq 1 ]; then
    local id ids stale=()
    ids="$(stale "${#dirs[@]}" "$unused")"
    while read -r id; do [ -z "$id" ] || stale+=("$id"); done <<<"$ids"
    if [ "${#stale[@]}" -gt 0 ]; then
      refused=1
      echo "STALE deny.toml ignores no workspace encounters: ${stale[*]}" >&2
      printf '### deny.toml\n\nIgnores no workspace encounters (delete them and their osv-scanner.toml entries): %s\n\n' "${stale[*]}" >>"$summary"
    fi
  fi
  rm -f -- "$unused"
  return "$refused"
}

# The ids every one of <workspaces> runs reported as not encountered in <not-detected>, one id a line per run: an
# ignore the graph no longer needs (root ADR-0414).
stale() {
  sort "$2" | uniq -c | awk -v n="$1" '$1 == n { print $2 }'
}

# The advisory ids a cargo-deny log reports as not encountered: the `id = "…"` line under each
# warning[advisory-not-detected], once each.
not_detected() {
  awk '/advisory-not-detected/ { want = 1; next }
       want && match($0, /id = "[A-Za-z0-9-]+"/) { print substr($0, RSTART + 6, RLENGTH - 7); want = 0 }' "$1" | sort -u
}

case "${1:-}" in
  check) shift; check "$@" ;;
  stale) shift; stale "$@" ;;
  *) fail "usage: $0 check <summary.md> [workspace-dir...] | stale <workspaces> <not-detected>" ;;
esac
