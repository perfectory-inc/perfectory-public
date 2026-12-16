#!/usr/bin/env bash
# Deploys one commit of main to this host, end to end (root ADR-0159): the steps an operator ran by
# hand from a copy outside the repository until 2026-10-07. foundation-autodeploy.sh runs it for
# each new main commit whose checks passed; an operator may run it the same way.
#
#   foundation-deploy.sh <40-hex commit on main>
#
# Root only. Every job list comes from orchestration/jobs.v1.json of the release being replaced:
# the DAGs paused and the services waited for are those of its jobs the new release holds
# (release_changes.py, root ADR-0308), and the jobs started once under the new
# release are those it marks `started_once_after_deploy`. Before the switch the new release runs the
# staging smoke (root ADR-0177); a smoke that fails refuses the release like any step before the
# switch. Stops at the first failure; every step is
# safe to re-run, and a run of the same commit again starts at the step that failed: each step that
# passed is one line of ${progress} (root ADR-0597), with the release it replaces, so the retry holds
# the jobs the first attempt held. A job that does not succeed after the switch does not fail the deploy or keep the
# DAGs paused (root ADR-0173): its unit's OnFailure alerts, the next scheduled run tries again, and
# the deploy's log names it. A deploy that stops before the release switch unpauses the DAGs again;
# one that stops during the switch leaves them paused and says so in capitals.
#
# The account that owns the Airflow runtime state (airflow-runtime.sh, $HOME/airflow-state) is the
# host's deployer; it is named in /etc/foundation-platform/release-deploy.conf as
# FOUNDATION_DEPLOYER=<account>, because it is a fact about the host, not about a release.
set -euo pipefail
# Every Python this deploy runs reads the release it installed, and some import from it (root
# ADR-0179's unpause order imports orchestration/dags). Run as root, Python would write __pycache__
# into that release, and release admission then refuses every job on it as "writable" (2026-10-10).
export PYTHONDONTWRITEBYTECODE=1
[[ ${EUID} == 0 ]] || { echo "foundation-deploy: run as root" >&2; exit 64; }
# Read now, before step 1 moves the control checkout this script runs from to the new commit.
source "$(dirname "${BASH_SOURCE[0]}")/deploy-start-once.sh"
sha="${1:-}"
[[ "${sha}" =~ ^[0-9a-f]{40}$ ]] || { echo "usage: foundation-deploy.sh <40-hex commit>" >&2; exit 64; }

host_conf=/etc/foundation-platform/release-deploy.conf
[[ -r "${host_conf}" ]] || { echo "foundation-deploy: ${host_conf} is missing (FOUNDATION_DEPLOYER=<account>)" >&2; exit 78; }
deployer="$(sed -n 's/^FOUNDATION_DEPLOYER=\([a-z_][a-z0-9_-]*\)$/\1/p' "${host_conf}" | tail -1)"
[[ -n "${deployer}" ]] && id "${deployer}" >/dev/null 2>&1 \
  || { echo "foundation-deploy: ${host_conf} names no existing FOUNDATION_DEPLOYER" >&2; exit 78; }
deployer_home="$(getent passwd "${deployer}" | cut -d: -f6)"

release_root=/opt/foundation-platform
control_root=/opt/perfectory-control
mirror=/var/lib/perfectory/control-source.git
# What this deploy holds, for the operator's starts (by-pnu-pack-operator.sh): its pid, then `*`
# from step 0 until the build is done, then the jobs its release holds until it is live (D5).
deploy_hold=/run/foundation-deploy-hold
# What the deploy is doing and since when, for node-exporter's textfile collector and the
# FoundationDeploy* alerts (root ADR-0321 §5). Under /var/lib, not /run: DAGs a deploy left paused
# stay paused across a reboot, and so does the series that says so.
deploy_metrics=/var/lib/perfectory/metrics/deploy.prom
identity="${control_root}/current/tools/github/repository-identity.json"
repository="https://github.com/$(python3 -I -B -c 'import json,sys; print(json.load(open(sys.argv[1]))["full_name"])' "${identity}").git"

log() { printf '\n==== %s\n' "$*"; }
as_deployer() { sudo -u "${deployer}" -H "$@"; }
airflow() { as_deployer bash "${release_root}/current/scripts/deploy/airflow-runtime.sh" exec airflow-scheduler airflow "$@"; }
# The jobs Dagster decides are held, released and started through Dagster (root ADR-0565), by the release
# now current; a release from before it has no such job (jobs_of dagster-decided lists none).
dagster_jobs() {
  python3 -I -B "${release_root}/current/scripts/deploy/job_orchestrator.py" "$1" \
    "${release_root}/current/orchestration/jobs.v1.json" "${@:2}"
}
# Which jobs missed an input event while paused (root ADR-0337), asked in the scheduler, which mounts
# the release at the same path; a release from before it has nothing to ask with and owes nothing.
owed_by_inputs() {
  local asks="${release_root}/current/scripts/deploy/owed_by_inputs.py"
  [[ -f "${asks}" ]] || return 0
  as_deployer bash "${release_root}/current/scripts/deploy/airflow-runtime.sh" exec airflow-scheduler python -I -B "${asks}" </dev/null
}

# The lists, from the job registry of the release now running.
jobs_of() {
  python3 -I -B - "$1" "${release_root}/current/orchestration/jobs.v1.json" <<'PY'
import json, os, sys
which, path = sys.argv[1], sys.argv[2]
# The list as this host runs it (job_specs.on_host, root ADR-0625): a job its host_scope leaves out is off
# here, so the deploy neither unpauses, starts nor owes it a run. A release from before it reads as written.
try:
    sys.path.insert(0, os.path.join(os.path.dirname(path), "dags"))
    from job_specs import on_host_file
    listing = on_host_file(path)
except ImportError:
    listing = json.load(open(path, encoding="utf-8"))
for job in listing["jobs"]:
    if which == "enabled" and job["enabled"]:
        print(job["id"])
    elif which == "disabled" and not job["enabled"]:
        print(job["id"])
    elif which == "units":
        # What step 0 stops or waits for (root ADR-0301, ADR-0308); a registry before ADR-0301 says
        # nothing, and a job that says nothing is waited for.
        print(job["id"], job["systemd_service"], "yes" if job.get("interruptible") is True else "no")
    elif which == "started-once" and job["enabled"] and job.get("started_once_after_deploy"):
        # One run's limit (root ADR-0270 §1), the sum job_specs.run_limit_minutes makes: the deploy
        # starts the unit itself, so it never waits for the host;
        # test_foundation_autodeploy holds the two to the same answer on the real list.
        print(job["systemd_service"], job["time_limit_minutes"] + job["stop_grace_minutes"], job["id"])
if which == "dagster-decided":
    # Held, released and started through Dagster, not an Airflow DAG: job_orchestrator.py's own answer
    # (root ADR-0565); a release from before it has none.
    import os
    deploy = os.path.join(os.path.dirname(path), "..", "scripts", "deploy")
    if os.path.isfile(os.path.join(deploy, "job_orchestrator.py")):
        sys.path.insert(0, deploy)
        from job_orchestrator import decided
        print("\n".join(decided(json.load(open(path, encoding="utf-8")))))
if which == "enabled-consumers-first":
    # Airflow drops an output event for a DAG that is still paused (root ADR-0179): the order is the
    # job registry's own dependency graph, consumers first (orchestration/dags/job_specs.py).
    import os
    dags = os.path.join(os.path.dirname(path), "dags")
    if os.path.isdir(dags):
        sys.path.insert(0, dags)
        from job_specs import unpause_order
        print("\n".join(unpause_order()))
    else:
        print("\n".join(job["id"] for job in listing["jobs"] if job["enabled"]))
if which == "deferred":
    # The enabled jobs the scheduler's runner did not start because a release build was running
    # (root ADR-0260); job_units.py of the running release says where it recorded them.
    import os
    deploy = os.path.join(os.path.dirname(path), "..", "scripts", "deploy")
    if os.path.isfile(os.path.join(deploy, "job_units.py")):
        sys.path.insert(0, deploy)
        from job_units import deferred
        enabled = {job["id"] for job in listing["jobs"] if job["enabled"]}
        print("\n".join(job for job in deferred() if job in enabled))
PY
}
mapfile -t jobs < <(jobs_of enabled)
mapfile -t disabled < <(jobs_of disabled)
# Which registered jobs run is release admission's answer, the one its build refuses on (root
# ADR-0184): asked here before step 1 moves the control checkout, so the deploy waits on the list the
# checkout it came from admits by. 0 nothing runs, 75 something does (listed), anything else: no answer.
admission="${control_root}/current/scripts/deploy/foundation-release-admission.py"
old="$(readlink -f "${release_root}/current")"; old="${old##*/}"
# What a deploy of ${sha} already did (root ADR-0597): `old <commit>`, the release it replaces, then
# `done <step>` for each step that passed. A retry after the release link moved reads the replaced
# release here, not the link. Removed when the deploy is done; a stale one is any other commit's.
progress_dir=/var/lib/perfectory/deploy-progress
progress="${progress_dir}/${sha}"
mkdir -p "${progress_dir}"
find "${progress_dir}" -maxdepth 1 -type f ! -name "${sha}" -delete
if [[ -s "${progress}" ]]; then
  recorded="$(sed -n 's/^old \([0-9a-f]\{40\}\)$/\1/p' "${progress}" | tail -1)"
  if [[ -n "${recorded}" && -d "${release_root}/releases/${recorded}" ]]; then
    old="${recorded}"
    done_before="$(sed -n 's/^done //p' "${progress}" | tr '\n' ' ')"
    printf 'foundation-deploy: finishing the deploy of %s over %s; done before: %s\n' "${sha}" "${old}" "${done_before}"
  else
    : >"${progress}"
  fi
fi
[[ -s "${progress}" ]] || printf 'old %s\n' "${old}" >"${progress}"
passed() { grep -qx "done $1" "${progress}"; }
mark() { printf 'done %s\n' "$1" >>"${progress}"; }

# A retiring host (config/deploy-steps.contract.json host_retiring, owner 2026-12-16) takes no release: its /data is
# full, and every deploy failed building the staging smoke's image. Its deploy pauses, builds, smokes and switches
# nothing and runs only the shutdown (scripts/ops/retire-host-data-plane.sh): the final dump streams to the bucket,
# then the host's timers and containers stop; volumes stay. While the dump runs the deploy exits 75, which
# foundation-autodeploy.sh asks again on its next tick without counting an attempt.
here="$(readlink -f "$(dirname "${BASH_SOURCE[0]}")")"
retiring="${here}/../../config/deploy-steps.contract.json"
if [[ -f "${retiring}" ]] \
  && python3 -I -B -c 'import json, sys; sys.exit(0 if json.load(open(sys.argv[1])).get("host_retiring") is True else 1)' "${retiring}"; then
  log "the host is retiring: ${sha} is not deployed, the data host shuts down (owner 2026-12-16)"
  if ! report="$(bash "${here}/../ops/retire-host-data-plane.sh")"; then
    printf '%s\n' "${report}"
    echo "foundation-deploy: the shutdown failed; the next attempt runs it again" >&2
    exit 1
  fi
  printf '%s\n' "${report}"
  if grep -q -E ': waiting' <<<"${report}"; then
    echo "foundation-deploy: the shutdown waits for the final dump; asking again on the next tick"
    exit 75
  fi
  rm -f "${progress}"
  echo "foundation-deploy: DONE: the data host is shut down"
  exit 0
fi

log "pre-flight: the approval settings ${sha}'s pending migrations wait for are set (root ADR-0259 §4)"
# Before step 0: a migration that would refuse in step 4 stops the deploy here, with no DAG paused
# and no container recreated. On 2026-10-14 #465's refused after activate had recreated the API,
# which stayed down about 30 minutes. The checker and its contract are the commit's own.
/bin/bash "${control_root}/current/scripts/github/safe-git-transport.sh" --anonymous --repository "${mirror}" \
  fetch -q --no-tags "${repository}" +refs/heads/main:refs/heads/main
git --git-dir="${mirror}" merge-base --is-ancestor "${sha}" refs/heads/main
preflight="$(mktemp -d /var/lib/perfectory/preflight-XXXXXX)"
git --git-dir="${mirror}" archive "${sha}" scripts/guard/migration-approval-gates.py \
  tools/ci/migration-approval-gates.contract.json platforms/foundation-platform/migrations \
  platforms/foundation-platform/scripts/deploy/migration-approval-preflight.py \
  platforms/foundation-platform/orchestration/dags/redact.py | tar -x -C "${preflight}"
preflight_status=0
python3 -I -B "${preflight}/platforms/foundation-platform/scripts/deploy/migration-approval-preflight.py" "${preflight}" -- \
  "${release_root}/current/scripts/deploy/foundation-runtime.sh" exec -T postgres \
  sh -c 'psql -X -q -A -t -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d "$POSTGRES_DB"' || preflight_status=$?
rm -rf "${preflight}"
((preflight_status == 0)) || exit "${preflight_status}"

log "pre-flight: what ${sha} changes and which jobs write it (root ADR-0270 §3 deploys D3, D5)"
# The answer names the jobs held until the release is live. A deploy that cannot tell holds every
# job, as before D5.
changes="$(mktemp -d /var/lib/perfectory/changes-XXXXXX)"
hold=("*")
# The lakehouse migration's inputs are its contract entry's (config/deploy-steps.contract.json), the
# same list its skip reads (root ADR-0308): a change that makes it run holds the writers of what it runs over.
release_changes() {
  local platform=platforms/foundation-platform inputs
  # Each archive goes to a file and is unpacked on its own: no pipeline decides an `||` (ADR-0012 rule 2).
  git --git-dir="${mirror}" archive "${sha}" "${platform}/scripts/deploy/release_changes.py" \
    "${platform}/scripts/deploy/deploy_steps.py" "${platform}/scripts/deploy/worker_autodeploy.py" \
    "${platform}/config/deploy-steps.contract.json" "${platform}/migrations" tools/release-build.contract.json \
    >"${changes}/release.tar" || return 1
  tar -x -C "${changes}" -f "${changes}/release.tar" || return 1
  # The job list and the pipeline graph: committed before root ADR-0418, generated after it and then
  # taken from the release CI built and signed (root ADR-0419), never rendered here.
  if git --git-dir="${mirror}" cat-file -e "${sha}:${platform}/orchestration/jobs.v1.json" 2>/dev/null; then
    git --git-dir="${mirror}" archive "${sha}" "${platform}/orchestration/jobs.v1.json" \
      "${platform}/docs/catalog/pipeline-graph.v1.json" >"${changes}/listed.tar" || return 1
    tar -x -C "${changes}" -f "${changes}/listed.tar" || return 1
  else
    "${admission}" generated "${sha}" "${changes}" || return 1
  fi
  inputs="$(python3 -I -c 'import json, sys
print("\n".join(sys.argv[2] + "/" + item for item in json.load(open(sys.argv[1]))["steps"]["lakehouse-migrate"]["inputs"]))' \
    "${changes}/${platform}/config/deploy-steps.contract.json" "${platform}")" || return 1
  # shellcheck disable=SC2086 # one tree path per word
  git --git-dir="${mirror}" archive "${sha}" ${inputs} >"${changes}/inputs.tar" || return 1
  tar -x -C "${changes}" -f "${changes}/inputs.tar" || return 1
  python3 -I -B "${changes}/${platform}/scripts/deploy/release_changes.py" \
    "${release_root}/releases/${old}" "${changes}/${platform}" --hold-file "${changes}/hold" --host || return 1
  mapfile -t hold <"${changes}/hold"
}
release_changes \
  || { hold=("*"); echo "foundation-deploy: cannot tell what ${sha} changes; every job is held until the release is live" >&2; }
# What step 0 drains (root ADR-0308): the held jobs and nothing else, since a release from the registry
# is pulled, not built, and a run keeps the release it started with (D1). A release the host builds
# (artifacts_from: server-build, the rollback of ADR-0276) needs the 22g builder, and by the memory
# budget nothing else fits beside it (ADR-0137 §3-4): every job, as before.
drain=("${hold[@]}")
artifacts_from="$(python3 -I -c 'import json, sys; print(json.load(open(sys.argv[1]))["artifacts_from"])' \
  "${changes}/tools/release-build.contract.json" 2>/dev/null)" || artifacts_from=""
[[ "${artifacts_from}" == registry ]] || drain=("*")
# A retry after step 7 gave the schedule back (it failed in step 8, 9 or 10) holds nothing again.
if passed 7; then hold=() drain=(); fi
: >"${changes}.hold"
((${#hold[@]} == 0)) || printf '%s\n' "${hold[@]}" >"${changes}.hold"
rm -rf "${changes}"
# Membership by key, never by matching a pattern against a joined list.
declare -A drained=()
for id in "${drain[@]}"; do drained["${id}"]=1; done
drains_all=no
[[ -z "${drained["*"]-}" ]] || drains_all=yes

# Root ADR-0441: a run keeps the release it started with (a job its physical release, an operator's
# run the one it pinned, FOUNDATION_RUN_RELEASE), so the deploy waits for no running job or operator
# unit, except when the release holds jobs: a held store is one a migration changes, and an
# operator's unit writes outside the job list, so which held store it writes cannot be told. Then the
# deploy waits for it (exit 75, the next tick asks again), as for a held job that cannot be stopped.
if ((${#drain[@]} > 0)); then
  operator_units=()
  # Assigned before it is read: a systemd that cannot answer is not "nothing runs" (ADR-0012 rule 2).
  units_running="$(python3 -I -B "$(dirname "${BASH_SOURCE[0]}")/job_units.py" running 'foundation-*')" \
    || { echo "foundation-deploy: systemd cannot tell which units run; ${sha} holds ${drain[*]}" >&2; exit 75; }
  # Amended by root ADR-0521: an operator's unit that declares the jobs whose assets it writes
  # (FOUNDATION_RUN_WRITES, by-pnu-pack-operator.sh) is waited for only when one of them is held; one
  # that declares nothing, or a release that holds every job, waits as before.
  while read -r unit _; do
    if [[ -n "${unit}" && "$(systemctl show -p Transient --value "${unit}")" == yes ]]; then
      writes="$(systemctl show -p Environment --value "${unit}" | tr ' ' '\n' \
                | sed -n 's/^FOUNDATION_RUN_WRITES=//p' | tail -1)" || writes=""
      if [[ "${drains_all}" == no && "${writes}" =~ ^[a-z][a-z0-9_]*(,[a-z][a-z0-9_]*)*$ ]]; then
        meets=""
        for id in ${writes//,/ }; do [[ -z "${drained["${id}"]-}" ]] || meets="${meets} ${id}"; done
        if [[ -z "${meets}" ]]; then
          echo "foundation-deploy: ${unit} writes ${writes}, none of what ${sha} holds; the deploy does not wait for it (root ADR-0521)" >&2
          continue
        fi
      fi
      operator_units+=("${unit}")
    fi
  done <<<"${units_running}"
  if ((${#operator_units[@]} > 0)); then
    echo "foundation-deploy: ${sha} holds ${drain[*]}; waiting for the operator's ${operator_units[*]} (root ADR-0441)" >&2
    exit 75
  fi
fi

log "0. pause and drain what ${sha} holds (root ADR-0308): ${drain[*]:-nothing}"
# From here until step 7 the drained DAGs are paused; every other job keeps its schedule and its run.
# A deploy that stops before the release switch gives the running release its schedule back; one that
# stops during the switch says loudly that the held ones stay paused (deploy-start-once.sh, root
# ADR-0173). A signal (the unit's time limit) ends it the same way.
phase=before-switch
trap 'status=$?; rm -f "${deploy_hold}" "${changes}.hold"
  deploy_paused_dags_on_exit "${status}" "${phase}" "${sha}" && deploy_metric_paused none; deploy_metric_end' EXIT
trap 'exit 143' TERM INT HUP
{ printf 'pid %s\n' "$$"; ((${#drain[@]} == 0)) || printf '%s\n' "${drain[@]}"; } >"${deploy_hold}"
deploy_metric_phase drain
declare -A enabled=()
for id in "${jobs[@]}"; do enabled["${id}"]=1; done
deploy_dagster_decided
if [[ "${drains_all}" == yes ]]; then
  deploy_metric_paused all
  deploy_pause_jobs "${jobs[@]}"
  echo "paused ${#jobs[@]} DAGs"
  # Disabled jobs are paused too (a no-op when already paused); nothing here unpauses them.
  for id in "${disabled[@]}"; do airflow dags pause "foundation_${id}" >/dev/null 2>&1 || true; done
else
  pausing=()
  for id in "${drain[@]}"; do
    [[ -n "${enabled["${id}"]-}" ]] || continue
    pausing+=("${id}")
  done
  count="${#pausing[@]}"
  deploy_pause_jobs "${pausing[@]}"
  echo "paused ${count} DAGs; every other job keeps its schedule and its run"
  ((count == 0)) || deploy_metric_paused held
fi
# The drained jobs' units, and those a deploy stops instead of waiting for (root ADR-0301 §2): an
# interruptible job is append-only and resumable (a bake resumes at its pin, root ADR-0310).
declare -A held_job=() stoppable=() stopped=()
while read -r id service interruptible; do
  [[ "${drains_all}" == yes || -n "${drained["${id}"]-}" ]] || continue
  held_job["${service}"]="${id}"
  [[ "${interruptible}" != yes ]] || stoppable["${service}"]=1
done < <(jobs_of units)
# A stopped run is owed a run, never lost (a job with retries 0 is not run again by Airflow): it is
# recorded where the runner records a job a release build deferred (job_units.py deferred-dir, root
# ADR-0260) before it is stopped, step 7 (or the EXIT trap) starts it, and the runner drops the record
# when it starts. A deploy that cannot record it waits for the run instead.
owed_dir="$(python3 -I -B "${release_root}/current/scripts/deploy/job_units.py" deferred-dir 2>/dev/null)" || owed_dir=""
owe_a_run() {
  local id="$1"
  [[ -n "${owed_dir}" ]] || return 1
  if [[ ! -d "${owed_dir}" ]]; then
    # The runner (its account) removes the record, so the directory is its home's owner's.
    mkdir -p "${owed_dir}" && chown --reference="${owed_dir%/*}" "${owed_dir}" || return 1
  fi
  date +%s >"${owed_dir}/${id}"
}
running=0
if ((${#drain[@]} > 0)); then
  running=75
  for _ in $(seq 1 1800); do
    running=0
    busy="$("${admission}" running-jobs)" || running=$?
    ((running == 75)) || break
    # Only a drained job is waited for; any other registered job runs on through the release switch.
    waiting=()
    while read -r unit _; do
      [[ -n "${unit}" && -n "${held_job["${unit}"]-}" ]] && waiting+=("${unit}")
    done <<<"${busy}"
    if ((${#waiting[@]} == 0)); then running=0; break; fi
    for unit in "${waiting[@]}"; do
      [[ -n "${stoppable["${unit}"]-}" && -z "${stopped["${unit}"]-}" ]] || continue
      stopped["${unit}"]=1
      if ! owe_a_run "${held_job["${unit}"]}"; then
        echo "foundation-deploy: cannot record ${unit} as owed a run (${owed_dir:-no deferred-dir}); waiting for it instead of stopping it" >&2
        continue
      fi
      # The run's turn ends `waiting`, not failed (root ADR-0260): the unit's SIGTERM is a success
      # (foundation-release-admission.conf) and the outcome ledger says why.
      python3 -I -B "${release_root}/current/scripts/deploy/job_units.py" record-outcome "${held_job["${unit}"]}" \
        "foundation-job-outcome waiting stopped by the deploy of ${sha:0:12}; owed a run" \
        || echo "foundation-deploy: cannot record the outcome of ${held_job["${unit}"]}" >&2
      systemctl stop --no-block "${unit}"
      echo "stopped ${unit}: ${sha} holds it and it is interruptible; it is owed a run, started when the deploy gives the schedule back (root ADR-0301, ADR-0260)"
    done
    busy="$(printf '%s\n' "${waiting[@]}")"
    sleep 10
  done
fi
case "${running}" in
  0) if ((${#drain[@]} == 0)); then echo "${sha} holds no job: nothing is paused, waited for or stopped"
     elif [[ "${drains_all}" == yes ]]; then echo "no registered job is running"
     else echo "no held job is running"; fi ;;
  75) echo "held jobs still running after 5h: $(tr '\n' ' ' <<<"${busy}")"; exit 1 ;;
  *) echo "foundation-deploy: release admission cannot tell which registered jobs run (exit ${running})" >&2; exit 1 ;;
esac

log "1. control checkout at ${sha} (fetched by the pre-flight)"
target="${control_root}/releases/${sha}"
if [[ ! -e "${target}" ]]; then
  staging="$(mktemp -d "${control_root}/releases/.staging.XXXXXX")"
  git --git-dir="${mirror}" archive "${sha}" | tar -x --no-same-owner -C "${staging}"
  # A commit with declared definitions does not commit what they generate (root ADR-0418): the control
  # checkout takes those files from the release CI built and signed, verified by the running control's
  # admission (root ADR-0419); nothing is rendered on this host.
  if [[ ! -e "${staging}/platforms/foundation-platform/orchestration/jobs.v1.json" ]]; then
    "${admission}" generated "${sha}" "${staging}"
  fi
  printf '%s\n' "${sha}" >"${staging}/.perfectory-control-commit"
  chown -R root:root "${staging}"; chmod -R u+rwX,go+rX,go-w "${staging}"; chmod 0755 "${staging}"
  mv -T "${staging}" "${target}"
fi
ln -sfn "releases/${sha}" "${control_root}/current.next"
mv -T "${control_root}/current.next" "${control_root}/current"
release="${control_root}/current/platforms/foundation-platform/scripts/deploy/foundation-release.sh"
deploy_metric_phase build

log "2. prepare (release admission: the signed release from the registry, or a build under the build lock)"
archive="$(mktemp /var/lib/perfectory/foundation-XXXXXX.tar.gz)"
# The same commit makes the same bytes (root ADR-0363 §7). An archive of a tree, not a commit, stamps
# every entry with the current time, so 2026-10-30 the retry of that commit made other bytes than its
# first try and prepare refused it ("already exists with a different archive"). The commit's own
# time fixes the entries; git's tar order is the tree's and its gzip writes no name or time (gzip -n).
committed_at="$(git --git-dir="${mirror}" show -s --format=%ct "${sha}")"
git --git-dir="${mirror}" archive --format=tar.gz --mtime="@${committed_at}" \
  -o "${archive}" "${sha}:platforms/foundation-platform"
if passed 2; then
  echo "prepared by an earlier attempt"
else
  "${release}" prepare "${sha}" "${archive}"
  mark 2
fi
rm -f "${archive}"

log "2b. the schedule comes back for every job ${sha} does not hold (root ADR-0270 §3, deploy D5)"
# A job ${sha} does not hold writes no table it changes and runs no migration, so it may run while the
# release is switched: a run keeps the release it started with (D1) and outlives the Airflow restart
# in step 5 (D2), and a run step 6 starts is joined, not doubled. The held jobs stay paused until
# step 7. Only a deploy that drained every job (a release built here, which ran alone, ADR-0137) has
# anything to give back now; otherwise no unheld DAG was paused.
if [[ "${drains_all}" == yes ]]; then
  deploy_unpause_unheld "${changes}.hold"
  if grep -qx '[*]' "${changes}.hold"; then :; elif [[ -s "${changes}.hold" ]]; then deploy_metric_paused held
  else deploy_metric_paused none; fi
else
  echo "no unheld DAG was paused"
fi
{ printf 'pid %s\n' "$$"; cat "${changes}.hold"; } >"${deploy_hold}.next" && mv -f "${deploy_hold}.next" "${deploy_hold}"
rm -f "${changes}.hold"

log "3. FLOOR config for ${sha} (from ${old})"
floor="$(mktemp /var/lib/perfectory/floor-XXXXXX.env)"
cp "${release_root}/config/${old}/building-register-floor.env" "${floor}"
image="$(python3 -I -B -c 'import json,sys; print(json.load(open(sys.argv[1]))["publisher_image"])' "${release_root}/artifacts/${sha}/build.json")"
sed -i -e "s|^FOUNDATION_PLATFORM_REMOTE_LAKEHOUSE_ROOT=.*|FOUNDATION_PLATFORM_REMOTE_LAKEHOUSE_ROOT=${release_root}/releases/${sha}|" \
  -e "s|^FOUNDATION_PLATFORM_LAKEHOUSE_CONTROL_IMAGE=.*|FOUNDATION_PLATFORM_LAKEHOUSE_CONTROL_IMAGE=${image}|" "${floor}"
chown root:root "${floor}"; chmod 0644 "${floor}"
if passed 3; then echo "configured by an earlier attempt"; else "${release}" floor-config "${sha}" "${floor}"; mark 3; fi
rm -f "${floor}"

log "3a. settings of ${sha}: every value the host's environment files hold is one it accepts (root ADR-0410 R1)"
# The new release refuses a blank or unusable setting at a command's start (W126f); asked here of each file the
# units load, as systemd gives it to them, so such a value fails the deploy before the switch and the running
# release stays. The check names a setting and its reason, never its value. It runs as a one-off user of its own
# with no network: the files' secrets reach no account that runs anything else, and the check can send them nowhere.
if passed 3a; then echo "passed in an earlier attempt"; else
  for file in /etc/foundation-platform/*.env "${release_root}/config/${sha}"/*.env; do
    [[ -f "${file}" ]] || continue
    systemd-run --quiet --wait --pipe --collect -p DynamicUser=yes -p PrivateNetwork=yes -p NoNewPrivileges=yes \
      -p EnvironmentFile="${file}" "${release_root}/artifacts/${sha}/foundation-outbox-publisher" check-settings \
      || { echo "foundation-deploy: ${file} holds a setting ${sha} refuses" >&2; exit 1; }
  done
  mark 3a
fi

log "3b. staging smoke of ${sha}: a few real inputs under staging/ and foundation_staging (root ADR-0177)"
# Still before the switch: a smoke that fails stops the deploy here, nothing of the new release is
# active, and the EXIT trap gives the running release its schedule back.
if passed 3b; then echo "passed in an earlier attempt"; else "${release}" staging-smoke "${sha}"; mark 3b; fi

log "4. activate, migrate, timers"
phase=switching
deploy_metric_phase switch
if passed 4; then
  echo "activated and migrated by an earlier attempt"
else
  "${release}" activate "${sha}"
  # The unit files follow `current` at once, not after the migration (2026-11-21: 16G past 11:13Z).
  "${release}" units
  "${release}" migrate --skip-unchanged
  "${release}" timers "${deployer_home}/airflow-state/scheduler_ed25519.pub"
  "${release}" status | tail -3
  mark 4
fi

log "5. Airflow picks up the release's DAGs and pools"
if passed 5; then echo "done by an earlier attempt"; else
  as_deployer bash "${release_root}/current/scripts/deploy/airflow-runtime.sh" up -d
  mark 5
fi

# The release is live: it holds nothing any more. Cleared before step 6 and 7 start what is owed, since
# the host's forced command makes a start of a held job wait and owe itself (root ADR-0565 §5).
rm -f "${deploy_hold}"

log "6. start once, under the new release, each job its registry marks started_once_after_deploy"
# Then 7: unpause the enabled DAGs, whatever those runs did (deploy-start-once.sh, root ADR-0173).
phase=after-switch
deploy_metric_phase start-once
if passed 7; then echo "the schedule came back in an earlier attempt"; else start_once_then_unpause "${sha}"; mark 7; fi
deploy_metric_paused none
rm -f "${deploy_hold}"
phase=done

# The check every job's ExecStartPre runs: a release this deploy left unadmissible (2026-10-10, root
# imports wrote bytecode into it) fails the deploy here, not every job at its next start.
if ! "${control_root}/current/scripts/deploy/foundation-release-admission.py" verify-current; then
  echo "foundation-deploy: RELEASE ADMISSION REFUSES THE RELEASE JUST INSTALLED; every job on it will be refused" >&2
  exit 1
fi

log "8. the monitoring containers follow the release (only those whose files changed)"
# After the DAGs are back, as the catalog: 2026-11-10 Prometheus outlived its health check inside
# `migrate` and left every held DAG paused; one that fails here fails the deploy and alerts, and
# no job waits on it.
deploy_metric_phase observability
if passed 8; then echo "done by an earlier attempt"; else "${release}" observability; mark 8; fi

log "9. the data catalog's containers follow the release (only services whose config changed)"
# After the DAGs are back: a catalog that fails to come up fails the deploy and alerts, and no job
# waits on it.
deploy_metric_phase datahub
if passed 9; then echo "done by an earlier attempt"; else "${release}" datahub; mark 9; fi

log "10. the query engine follows the release (only when its compose config or a mounted file changed)"
# After the DAGs are back, as the catalog: a recreate drops the queries in flight, which retry, and a
# Trino that does not answer fails the deploy and alerts (root ADR-0504).
deploy_metric_phase trino
if passed 10; then echo "done by an earlier attempt"; else "${release}" trino; mark 10; fi

log "11. the data host's shutdown (scripts/ops/retire-host-data-plane.sh, owner 2026-12-16)"
# Last, so nothing an earlier step brings up outlives it: the final database dump first (its own unit; until its
# checksum is in the bucket this says waiting and the next deploy asks again), then the timers, this autodeploy and
# every non-AI container off, volumes kept. A failure here fails nothing: the next deploy runs it again.
deploy_metric_phase retire-data-plane
if passed 11; then echo "done by an earlier attempt"; else "${release}" retire-data-plane || true; mark 11; fi

rm -f "${progress}"
log "DONE: production runs ${sha}"
readlink "${release_root}/current"
