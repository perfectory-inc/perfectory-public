#!/usr/bin/env bash
# Part of foundation-release-test.sh (sourced by it, split out for its line limit): the prune
# program's mutations. Each one must make the prune rehearsals it targets fail. Needs the rehearsal's
# test root, repo root, release script and prune program, and its prune_* rehearsal functions.
rehearse_prune_mutations() {
  local test_root="$1" repo_root="$2" release_script="$3" prune_program="$4"
  # The prune is its own program (foundation-release-prune.py): its mutations go there, and the
  # installer copy runs pointed at the mutated program. The copy sits in a tree of the release's shape, so it
  # imports the shared redaction (orchestration/dags/redact.py) as the program does and fails only by its mutation.
  mutate_prune() {
    local name="$1" expression="$2"
    local tree="${test_root}/mutated-${name}"
    local program="${tree}/scripts/deploy/foundation-release-prune.py"
    mkdir -p "${tree}/scripts/deploy" "${tree}/orchestration/dags"
    cp "${repo_root}/orchestration/dags/redact.py" "${tree}/orchestration/dags/redact.py"
    sed "${expression}" "${prune_program}" >"${program}"
    if cmp -s "${prune_program}" "${program}"; then
      printf 'mutation %s changed nothing; its expression no longer matches the prune program\n' "${name}" >&2
      exit 1
    fi
    sed "s|^prune_program=.*|prune_program=\"${program}\"|" "${release_script}" >"${test_root}/${name}.sh"
    chmod +x "${test_root}/${name}.sh"
  }
  mutate_prune shared-image-holds 's/(own - kept_images) | set(tags)/own | set(tags)/'
  mutate_prune shared-image-removed 's/found\[0\] in kept_images and found\[0\] not in kept_tagged/False/'
  for name in shared-image-holds shared-image-removed; do
    if prune_shared_image_rehearsal "${test_root}/${name}.sh" 2>/dev/null; then
      printf 'prune shared-image rehearsal passed with mutation %s\n' "${name}" >&2
      exit 1
    fi
    printf 'prune-%s-mutation=refused\n' "${name}"
  done
  mutate_prune without-unseal 's/        admission.set_immutable(path, False)/        pass/'
  # The registry's images: one a release here records stays, and none goes while an admission pulls.
  mutate_prune registry-takes-recorded 's/ - recorded)/)/'
  mutate_prune registry-during-pull 's/^    if pulling:/    if False:/'
  for name in without-unseal registry-takes-recorded registry-during-pull; do
    if prune_rehearsal "${test_root}/${name}.sh" 2>/dev/null; then
      printf 'prune rehearsal passed with mutation %s\n' "${name}" >&2
      exit 1
    fi
    printf 'prune-%s-mutation=refused\n' "${name}"
  done
  mutate_prune without-build-lock 's/build_lock.enter_context(admission.release_build_lock())/pass/'
  if prune_rehearsal "${test_root}/without-build-lock.sh" 2>/dev/null; then
    printf 'prune rehearsal passed without taking the release build lock\n' >&2
    exit 1
  fi
  grep -q '^prune-ok ' "${test_root}/prune.log"
  printf 'prune-without-build-lock-mutation=refused\n'

  # The emergency rule is what keeps the oldest release here: without it this rehearsal must fail.
  mutate_prune without-emergency '/retention rule: the emergency return/d'
  if prune_rehearsal "${test_root}/without-emergency.sh" 2>/dev/null; then
    printf 'prune rehearsal passed with the emergency-keep rule removed\n' >&2
    exit 1
  fi
  printf 'prune-emergency-rule-mutation=refused\n'
}
