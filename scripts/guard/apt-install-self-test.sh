#!/usr/bin/env bash
# Proves scripts/ci/apt-install.sh survives the outage it was written for.
#
# The incident: from about 13:50Z on 2026-11-11 the hosted runners could not resolve any ubuntu.com
# mirror, and every apt-get in CI ran 20 s per name per file until the job failed (#1267, #1313,
# #1323, #1329). On a GitHub-hosted runner this test blocks those mirrors in /etc/hosts and requires
# a real install to pass through a fallback mirror, then blocks every mirror and requires the same
# install from the package cache with no network. Anywhere, it requires a package the machine already
# has, by dpkg or by its command, never to reach apt.
#
# What it proves must not depend on the live archive's versions (2026-12-02, #1812, 3 of 3 runs): the
# package is a leaf (hello: libc6 >= 2.38, nothing pinned to an exact version the runner image already
# has, unlike libsasl2-dev, which pins libsasl2-2), and the cases that compare a kept set with an index read
# both from one dated Ubuntu snapshot (PERFECTORY_APT_SNAPSHOT), never from two live mirrors: a libsasl2
# update reached the runner's mirror before the fallback mirror the set had come from, and no kept file
# matched by name.
set -euo pipefail
cd "$(dirname "$0")/../.."

script="scripts/ci/apt-install.sh"
test_root="$(mktemp -d)"
hosts_backup=""
cleanup() {
  if [ -n "$hosts_backup" ] && [ -f "$hosts_backup" ]; then
    sudo cp "$hosts_backup" /etc/hosts
  fi
  case "${test_root:-}" in
    /tmp/*|/var/tmp/*|[A-Za-z]:/*) [ ! -e "$test_root" ] || sudo -n rm -rf -- "$test_root" 2>/dev/null || rm -rf -- "$test_root" ;;
    *) echo "apt-install-self-test: refusing unsafe cleanup" >&2 ;;
  esac
}
trap cleanup EXIT

fail() {
  echo "FAIL apt-install-self-test: $*" >&2
  exit 1
}

# --- anywhere: what is already there is never fetched ---------------------------------------------
fake_bin="$test_root/bin"
mkdir -p "$fake_bin"
cat >"$fake_bin/dpkg-query" <<'SH'
#!/usr/bin/env bash
# Reports only libpresent-dev as installed.
for argument in "$@"; do package="$argument"; done
[ "$package" = libpresent-dev ] && printf installed
exit 0
SH
for command in cmake psql; do
  printf '#!/usr/bin/env bash\nexit 0\n' >"$fake_bin/$command"
done
chmod +x "$fake_bin"/*
if ! output="$(PATH="$fake_bin:$PATH" GITHUB_ACTIONS='' bash "$script" cmake libpresent-dev postgresql-client 2>&1)"; then
  fail "a package present by dpkg or by its command still went to apt: $output"
fi
grep -q 'already installed' <<<"$output" || fail "expected 'already installed', got: $output"
echo "ok apt-install-self-test: installed packages are not fetched (dpkg, a command, psql for postgresql-client)"

# --- a GitHub-hosted runner: the outage itself --------------------------------------------------
if [ "${GITHUB_ACTIONS:-}" != true ] || [ -z "${ImageVersion:-}" ] || ! sudo -n true 2>/dev/null \
  || ! grep -q '^ID=ubuntu' /etc/os-release 2>/dev/null; then
  echo "ok apt-install-self-test: the mirror outage cases run on a GitHub-hosted Ubuntu runner only"
  exit 0
fi

package=hello
# A dated Ubuntu snapshot: its index and its files never change (no pocket of it carries Valid-Until).
snapshot=20261201T000000Z
if [ "$(dpkg-query -W -f='${db:Status-Status}' "$package" 2>/dev/null || true)" = installed ]; then
  sudo dpkg --purge "$package" >/dev/null
fi
cache="$test_root/cache"
hosts_backup="$test_root/hosts"
cp /etc/hosts "$hosts_backup"

block() {
  local host
  sudo cp "$hosts_backup" /etc/hosts
  for host in "$@"; do
    # TEST-NET-1 (RFC 5737) is never routed, so a connection stalls like the outage's resolver did; the probe must bound it.
    printf '192.0.2.1 %s\n' "$host" | sudo tee -a /etc/hosts >/dev/null
  done
}

# The runner's own list names its mirrors (the 20261116 image dropped azure.archive.ubuntu.com for
# archive.ubuntu.com and security.ubuntu.com); block what it names, not a host the image once had.
mapfile -t listed < <(awk '!/^#/ && NF {print $1}' /etc/apt/apt-mirrors.txt 2>/dev/null | sed -E 's#^[a-z]+://([^/]+).*#\1#' || true)
[ "${#listed[@]}" -ge 1 ] || listed=(archive.ubuntu.com)
official=(azure.archive.ubuntu.com archive.ubuntu.com security.ubuntu.com "${listed[@]}")
mapfile -t fallbacks < <(sed -n 's#^  "http://\([^/"]*\)/.*#\1#p' "$script" || true)
[ "${#fallbacks[@]}" -ge 3 ] || fail "could not read the fallback mirrors from $script"

block "${official[@]}"
started=$SECONDS
if ! output="$(PERFECTORY_APT_CACHE_DIR="$cache" GITHUB_ENV="$test_root/env" bash "$script" "$package" 2>&1)"; then
  printf '%s\n' "$output" >&2
  fail "with every ubuntu.com mirror blocked, the install did not reach a fallback"
fi
took=$((SECONDS - started))
[ "$(dpkg-query -W -f='${db:Status-Status}' "$package" || true)" = installed ] || fail "$package is not installed after the fallback install"
for host in "${listed[@]}"; do
  host_lines="$(grep -F "://$host/" <<<"$output" || true)"
  grep -qF "mirror did not answer in" <<<"$host_lines" || fail "the runner's blocked mirror $host was not probed out: $output"
done
grep -q '^PERFECTORY_APT_CACHE_SAVE=[0-9a-f]\{64\}$' "$test_root/env" || fail "the download did not ask the workflow to save the cache"
ls "$cache"/*/complete >/dev/null 2>&1 || fail "the downloaded set was not kept in the cache"
echo "ok apt-install-self-test: every ubuntu.com mirror blocked, installed through a fallback in ${took}s"

sudo dpkg --purge "$package" >/dev/null
block "${official[@]}" "${fallbacks[@]}"
started=$SECONDS
if ! output="$(PERFECTORY_APT_CACHE_DIR="$cache" GITHUB_ENV="$test_root/env" bash "$script" "$package" 2>&1)"; then
  printf '%s\n' "$output" >&2
  fail "with every mirror blocked, the cached set did not install"
fi
took=$((SECONDS - started))
grep -q '(no network)' <<<"$output" || fail "the second install did not come from the cache: $output"
[ "$(dpkg-query -W -f='${db:Status-Status}' "$package" || true)" = installed ] || fail "$package is not installed from the cache"
echo "ok apt-install-self-test: every mirror blocked, installed from the package cache in ${took}s"

# --- another runner image: the kept files are used, not downloaded again ---------------------------
# GitHub runs several image versions at once and main saves the cache from one (2026-11-17..19: 18
# of 30 Postgres integration runs were on another and downloaded 29.8 MB again, 12 for 450-640 s).
# A set is kept from the snapshot and renamed to an image that is not this one; the index is read from
# the same snapshot, and the package file itself must come from the kept set.
sudo dpkg --purge "$package" >/dev/null
sudo cp "$hosts_backup" /etc/hosts
cache="$test_root/snapshot-cache"
if ! output="$(PERFECTORY_APT_SNAPSHOT="$snapshot" PERFECTORY_APT_CACHE_DIR="$cache" GITHUB_ENV="$test_root/env" bash "$script" "$package" 2>&1)"; then
  printf '%s\n' "$output" >&2
  fail "the install from snapshot $snapshot failed"
fi
grep -qF "mirrors, in order: https://snapshot.ubuntu.com/ubuntu/$snapshot/" <<<"$output" || fail "the install did not read snapshot $snapshot: $output"
sudo dpkg --purge "$package" >/dev/null
kept_marks=("$cache"/*/complete)
mv "${kept_marks[0]%/complete}" "$cache/ubuntu24-00000000.0.0-amd64-0000000000000000"
if ! output="$(PERFECTORY_APT_SNAPSHOT="$snapshot" PERFECTORY_APT_CACHE_DIR="$cache" GITHUB_ENV="$test_root/env" bash "$script" "$package" 2>&1)"; then
  printf '%s\n' "$output" >&2
  fail "with a set kept for another image, the install failed"
fi
grep -Eq 'kept from another runner image: [1-9]' <<<"$output" || fail "the files kept for another image were not used: $output"
grep -q 'Need to get 0 B/' <<<"$output" || fail "a package file kept for another image was downloaded again: $output"
state="$(dpkg-query -W -f='${db:Status-Status}' "$package")" || state=""
[ "$state" = installed ] || fail "$package is not installed from the files kept for another image"
echo "ok apt-install-self-test: a set kept for another image is reused, nothing downloaded again"

# A kept file whose bytes are not the index's is not used.
sudo dpkg --purge "$package" >/dev/null
kept_marks=("$cache"/*/complete)
mv "${kept_marks[0]%/complete}" "$cache/ubuntu24-00000000.0.0-amd64-0000000000000000"
for file in "$cache"/ubuntu24-00000000.0.0-amd64-0000000000000000/*.deb; do
  size="$(stat -c %s "$file")"
  head -c "$size" /dev/zero >"$file.zero" && mv "$file.zero" "$file"
done
if ! output="$(PERFECTORY_APT_SNAPSHOT="$snapshot" PERFECTORY_APT_CACHE_DIR="$cache" GITHUB_ENV="$test_root/env" bash "$script" "$package" 2>&1)"; then
  printf '%s\n' "$output" >&2
  fail "with a damaged kept set, the install failed"
fi
grep -q 'kept from another runner image: 0$' <<<"$output" || fail "a kept file with the wrong bytes was used: $output"
state="$(dpkg-query -W -f='${db:Status-Status}' "$package")" || state=""
[ "$state" = installed ] || fail "$package is not installed after refusing the damaged file"
echo "ok apt-install-self-test: a kept file with the wrong bytes is downloaded again, not installed"
