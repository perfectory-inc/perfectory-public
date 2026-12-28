#!/usr/bin/env bash
# Push one built and signed release to GitHub's container registry (owner decision
# 2026-10-19), with the job's own GITHUB_TOKEN: no stored secret.
#
#   release-push.sh <release-dir> <owner>
#
# The package is tools/release-build.contract.json registry.package under <owner>, the one name the
# server's release admission pulls from too.
#
# <release-dir> is what scripts/deploy/foundation-release-build.py wrote (an OCI layout over
# blobs/sha256 naming each image) plus the workflow's manifest.sigstore.json. Each image goes up
# byte for byte (skopeo --preserve-digests), so the registry holds exactly the digests the
# provenance attestation signed, as <commit>-<image>. Last, the manifest and its bundle go up as
# one small image tagged release-<commit>: a release is visible only once everything it names is
# there. A release-<commit> already there with another manifest is never replaced; the run fails.
#
# Each push's own answer is the first check: skopeo writes the digest of the manifest it put
# (--digestfile), which must be the signed one. Then the registry is read back by that digest, not by
# the tag: GHCR answers a read of something just pushed with "manifest unknown" for a while (eventual
# consistency; 2026-12-02 run 46795321286 failed the 9ceef878 release on a tag it had pushed a second
# before, and the tag was there minutes later). The read is retried after each of the contract's
# registry.read_delays_seconds (about a minute in all; RELEASE_PUSH_READ_DELAYS overrides them for the self-test);
# still unreadable after the last, the run fails.
set -euo pipefail

release="${1:?usage: release-push.sh <release-dir> <owner>}"
owner="$(printf '%s' "${2:?usage: release-push.sh <release-dir> <owner>}" | tr '[:upper:]' '[:lower:]')"
contract="$(cd "$(dirname "$0")/../.." && pwd)/tools/release-build.contract.json"
package="$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1], encoding="utf-8"))["registry"]["package"])' "$contract" | tr -d '\r')"
repository="ghcr.io/$owner/$package"
: "${GITHUB_TOKEN:?the job token}" "${GITHUB_ACTOR:?}"
[[ "$repository" =~ ^ghcr\.io/[a-z0-9._-]+/[a-z0-9._-]+$ ]] || { echo "FAIL release-push: $repository is not ghcr.io/<owner>/<package>" >&2; exit 1; }

json() { python3 -c "import json, sys; m = json.load(open(sys.argv[1], encoding='utf-8')); $1" "$release/manifest.json" | tr -d '\r'; }
commit="$(json 'print(m["source_commit"])')"
[[ "$commit" =~ ^[0-9a-f]{40}$ ]] || { echo "FAIL release-push: the manifest names no commit" >&2; exit 1; }
[ -s "$release/manifest.sigstore.json" ] || { echo "FAIL release-push: $release has no manifest.sigstore.json" >&2; exit 1; }

bash "$(dirname "$0")/ghcr-login.sh" skopeo >/dev/null

work="$(mktemp -d)"
trap 'rm -rf -- "$work"' EXIT
contract_delays="$(python3 -c 'import json, sys; print(" ".join(str(each) for each in json.load(open(sys.argv[1], encoding="utf-8"))["registry"]["read_delays_seconds"]))' "$contract" | tr -d '\r')"
read -r -a delays <<<"${RELEASE_PUSH_READ_DELAYS:-$contract_delays}"

# The raw manifest the registry serves at <ref> hashes to <digest>; retried after each delay while GHCR
# catches up with a push.
readable() {
  local ref="$1" digest="$2" delay stored
  for delay in 0 "${delays[@]}"; do
    sleep "$delay"
    stored="$(skopeo inspect --raw "docker://$ref" 2>/dev/null | sha256sum | cut -d' ' -f1)" || continue
    [ "sha256:$stored" = "$digest" ] && return 0
  done
  return 1
}

images="$(json 'print("\n".join(n + " " + i["oci_manifest"] for n, i in m["images"].items()))')"
[ -n "$images" ] || { echo "FAIL release-push: the manifest names no images" >&2; exit 1; }
while read -r name digest; do
  skopeo copy --command-timeout 10m --quiet --retry-times 3 --preserve-digests --digestfile "$work/pushed" "oci:$release:$name" "docker://$repository:$commit-$name"
  pushed="$(tr -d '\r\n' <"$work/pushed")"
  [ "$pushed" = "$digest" ] || { echo "FAIL release-push: $name went up as $pushed, not $digest" >&2; exit 1; }
  readable "$repository@$digest" "$digest" || {
    echo "FAIL release-push: $name ($digest) is not readable from the registry after ${#delays[@]} retries" >&2
    exit 1
  }
  echo "release-push: $repository@$digest ($name)"
done <<<"$images"

tag="$repository:release-$commit"
if skopeo inspect --raw "docker://$tag" >/dev/null 2>&1; then
  mkdir "$work/existing"
  skopeo copy --command-timeout 10m --quiet "docker://$tag" "dir:$work/existing"
  # The manifest is one small layer of two files; it must be this manifest, byte for byte.
  layer="$(python3 -c 'import json, sys; print(json.load(open(sys.argv[1]))["layers"][0]["digest"].split(":")[1])' "$work/existing/manifest.json")"
  tar -xzf "$work/existing/$layer" -C "$work/existing" manifest.json
  cmp -s "$work/existing/manifest.json" "$release/manifest.json" || {
    echo "FAIL release-push: $tag is already published with another manifest; a release is never replaced" >&2
    exit 1
  }
  echo "release-push: $tag already published with this manifest"
  exit 0
fi
python3 "$(dirname "$0")/release-manifest-image.py" "$release" "$work/layout"
skopeo copy --command-timeout 10m --quiet --retry-times 3 --preserve-digests "oci:$work/layout:release" "docker://$tag"
echo "release-push: $tag"
