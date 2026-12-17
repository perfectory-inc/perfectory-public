#!/usr/bin/env bash
# The one Rust setup every CI job that runs cargo goes through (root ADR-0155).
#
# It installs the toolchain the root rust-toolchain.toml pins and exports, for
# every later step of the job, the registry settings that make a cold crates.io
# download survive a flaky network. Before it, five copies of the setup lived in
# the workflows: the jobs that used dtolnay/rust-toolchain silently got
# CARGO_HTTP_MULTIPLEXING=false from that action, the jobs that called rustup
# directly did not, and on 2026-10-06 two of the latter failed whole pull
# requests with "curl failed [16] Error in the HTTP2 framing layer".
#
# It runs only as the first step of .github/actions/rust-setup, whose next step
# (Swatinem/rust-cache) hashes CARGO_* and RUST* into its key, so these values
# are exported before it. tools/conftest/workflow refuses a job that runs cargo
# without that action first or installs a toolchain any other way.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"

fail() {
  echo "FAIL rust-setup: $*" >&2
  exit 1
}

[ -n "${GITHUB_ENV:-}" ] || fail "GITHUB_ENV is unset; this script configures a GitHub Actions job"

channel="$(sed -n 's/^channel[[:space:]]*=[[:space:]]*"\([^"]*\)"[[:space:]]*$/\1/p' "$root/rust-toolchain.toml")"
case "$channel" in
  [0-9]*.[0-9]*.[0-9]*) ;;
  *) fail "rust-toolchain.toml must pin an exact channel, found '${channel}'" ;;
esac

# Registry robustness. HTTP/2 multiplexing is what the curl framing error comes
# from (rust-lang/cargo#12202 is the same failure); HTTP/1.1 with ten retries
# and the sparse index is what cargo itself recommends for CI.
settings=(
  "CARGO_NET_RETRY=10"
  "CARGO_HTTP_MULTIPLEXING=false"
  "CARGO_HTTP_TIMEOUT=60"
  "CARGO_REGISTRIES_CRATES_IO_PROTOCOL=sparse"
  "RUSTUP_MAX_RETRIES=10"
  # CI builds once from clean sources; incremental state only bloats the cache.
  "CARGO_INCREMENTAL=0"
  "CARGO_TERM_COLOR=always"
  # The nextest profile every workspace's .config/nextest.toml defines for CI (root ADR-0269).
  "NEXTEST_PROFILE=ci"
  # The marker xtask checks before it runs in CI (a job that reaches cargo only through a script).
  "PERFECTORY_RUST_SETUP=$channel"
)
for setting in "${settings[@]}"; do
  export "${setting?}"
  printf '%s\n' "$setting" >>"$GITHUB_ENV"
done

# RUSTUP_MAX_RETRIES retries at once, so an outage longer than a few seconds
# still fails the job: on 2026-10-10 a merge-queue run lost both identity jobs
# when every retry of the channel manifest download ran out within 30 s. Wait
# longer between whole attempts; a partial install is resumed by the next one.
waits=(15 30 60 120)
for attempt in 1 2 3 4 5; do
  if rustup toolchain install "$channel" --profile minimal \
    --component rustfmt --component clippy --no-self-update; then
    break
  fi
  [ "$attempt" -lt 5 ] || fail "rustup could not install ${channel} after ${attempt} attempts"
  wait_seconds="${waits[$((attempt - 1))]}"
  echo "rust-setup: toolchain install attempt ${attempt} failed; retrying in ${wait_seconds}s" >&2
  sleep "$wait_seconds"
done
rustup default "$channel"
# The pinned toolchain is the only one left. Swatinem/rust-cache hashes every installed toolchain
# into its key (v2.9.0, Swatinem/rust-cache#293), and the runner image's own `stable` changes when
# GitHub rolls out a new image: on 2026-11-18 runners with stable 1.99.1 and 1.100.0 saved the
# gongzzang dependency cache under two keys (2 x 1,108 MB), and the repository passed its cache cap.
rustup toolchain list --quiet | awk '{print $1}' | while read -r toolchain; do
  case "$toolchain" in
    "$channel"-*) ;;
    *) rustup toolchain uninstall "$toolchain" ;;
  esac
done
rustc --version
cargo --version
