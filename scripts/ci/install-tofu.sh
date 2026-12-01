#!/usr/bin/env bash
# The version contract's OpenTofu on a CI runner (root ADR-0627 §7): the binary copied out of the pinned
# image by digest (tools/technology-versions.contract.json, the same pin the host's edge settings run), the
# way OpenTofu's documentation asks since 1.10 (copy /usr/local/bin/tofu from the official image; the image is
# no longer meant to be run). One pin, no second download to keep in step.
#
# Usage: install-tofu.sh <directory>   writes <directory>/tofu and checks it reports the pinned version.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
destination="${1:?usage: $0 <directory>}"

pin="$(python3 - "$root/tools/technology-versions.contract.json" <<'PY'
import json
import sys

images = json.load(open(sys.argv[1], encoding="utf-8"))["container_images"]
[reference] = [name for name in images if name.startswith("ghcr.io/opentofu/opentofu:")]
print(f"{reference.split(':', 1)[1]} {reference.split(':', 1)[0]}@{images[reference]}")
PY
)"
version="${pin%% *}"
image="${pin#* }"

mkdir -p "$destination"
container="$(docker create "$image")"
trap 'docker rm "$container" >/dev/null' EXIT
docker cp "$container:/usr/local/bin/tofu" "$destination/tofu"
chmod 0755 "$destination/tofu"
reported="$("$destination/tofu" version -json | python3 -c 'import json, sys; print(json.load(sys.stdin)["terraform_version"])')"
if [ "$reported" != "$version" ]; then
  echo "FAIL install-tofu: $image holds OpenTofu $reported, the contract pins $version" >&2
  exit 1
fi
echo "install-tofu: OpenTofu $version from $image"
