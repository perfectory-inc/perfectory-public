#!/usr/bin/env bash
# One step of the rollout before the service moves: run one one-off task and wait
# until it has stopped with every container exited 0 (the bootstrap, or the migrate task whose containers
# run in order: open, migrate, grants, finalize). Anything else fails this script, so OpenTofu fails the
# apply before the service moves; the step stays tainted and the next apply runs it again.
# It exits 2 only when the task ran to its end and a container did not exit 0 (what the task checks failed), and 1 for
# everything else (it could not start or finish it), so a caller can tell a failed check from one that did not run.
# terraform_data.database_bootstrap and .database_migrate in foundation-database.tf run this.
# Prints task and container names and exit codes, never a log line: a failed psql statement can quote a password.
# Starting it is asked again, with a wait that starts at the contract's ecs.task_start.backoff.first_seconds and grows
# rate times to at most max_seconds, within the declared wait, in three cases: an execution role the same apply has
# just made is not yet one ECS can assume (IAM is eventually consistent: the first hardening apply, 2026-11-27, failed
# this way one second after making the role); Fargate refuses the start ("Capacity is unavailable at this time");
# and the task is not RUNNING within ecs.task_start.timeout_seconds (aws-apply 2026-12-20: a migrate task PENDING for
# 60 minutes), when no container of it has run, so it is stopped first and holds no lock.
#
# Environment (from foundation-database.tf): REGION, CLUSTER, SUBNETS (comma-separated), SECURITY_GROUP (comma-separated),
# TASK_DEFINITION (family:revision) and WAIT_MINUTES (the contract's database.one_off_wait_minutes). OVERRIDES, when
# set, is RunTask's overrides JSON: a retired Lakekeeper stack's drop runs its bootstrap definition with the drop SQL
# (scripts/deploy/aws-stack.py).
# AWS_PROFILE is the applier's; the provider's allowed_account_ids has already refused any other account.
set -euo pipefail

answer="$(mktemp)"
trap 'rm -f "$answer"' EXIT
overrides=()
if [ -n "${OVERRIDES:-}" ]; then overrides=(--overrides "$OVERRIDES"); fi
policy="$(python3 -c 'import json, sys
start = json.load(open(sys.argv[1], encoding="utf-8"))["ecs"]["task_start"]
print(start["timeout_seconds"], start["backoff"]["first_seconds"], start["backoff"]["rate"], start["backoff"]["max_seconds"])' \
  "$(dirname "${BASH_SOURCE[0]}")/../../config/aws-platform.contract.json")"
read -r start_timeout pause rate most <<<"$policy"
deadline=$((SECONDS + WAIT_MINUTES * 60))

# Waits and grows the wait, or fails when the next start would come after the declared wait.
again() {
  if ((SECONDS + pause >= deadline)); then
    printf 'FAIL pre-deploy: %s: %s, and the declared %s minutes are spent\n' "$TASK_DEFINITION" "$1" "$WAIT_MINUTES" >&2
    exit 1
  fi
  printf 'pre-deploy: %s: %s; starting it again in %s s\n' "$TASK_DEFINITION" "$1" "$pause"
  sleep "$pause"
  pause=$((pause * rate > most ? most : pause * rate))
}

# A step that failed before it stopped its own dead task (a container exited non-zero, so the next one waits for good)
# leaves that task PENDING without end (2026-12-20: four). Older than a step's whole wait, no step waits for it any longer:
# stop it. A task that runs, or whose containers have not failed, is never one of these.
left="$(aws ecs list-tasks --region "$REGION" --cluster "$CLUSTER" --started-by perfectory-platform-rollout \
  --query 'taskArns[]' --output text)"
if [ -n "$left" ] && [ "$left" != None ]; then
  # shellcheck disable=SC2086 # one word per task
  aws ecs describe-tasks --region "$REGION" --cluster "$CLUSTER" --tasks $left --output json >"$answer"
  dead="$(python3 -c 'import datetime, json, sys
old = datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(minutes=int(sys.argv[2]))
for task in json.load(open(sys.argv[1], encoding="utf-8"))["tasks"]:
    waits = task["lastStatus"] in ("PROVISIONING", "PENDING", "ACTIVATING")
    if waits and datetime.datetime.fromisoformat(task["createdAt"]) < old and any(c.get("exitCode") for c in task["containers"]):
        print(task["taskArn"])' "$answer" "$WAIT_MINUTES")"
  for task in $dead; do
    aws ecs stop-task --region "$REGION" --cluster "$CLUSTER" --task "$task" \
      --reason "a container exited non-zero before the task ran, in an earlier rollout" >/dev/null
    printf 'pre-deploy: stopped task %s, which an earlier rollout left waiting for a container that failed\n' "${task##*/}"
  done
fi

while :; do
  # shellcheck disable=SC2016 # the backticks are a JMESPath literal for the AWS CLI, not a command substitution
  if ! started="$(aws ecs run-task --region "$REGION" --cluster "$CLUSTER" --task-definition "$TASK_DEFINITION" \
    --launch-type FARGATE --started-by perfectory-platform-rollout "${overrides[@]}" \
    --network-configuration "awsvpcConfiguration={subnets=[$SUBNETS],securityGroups=[$SECURITY_GROUP],assignPublicIp=DISABLED}" \
    --query '[tasks[0].taskArn, join(`; `, failures[].reason)]' --output text 2>"$answer")"; then
    if grep -q 'unable to assume the role' "$answer"; then
      again 'ECS cannot yet assume its execution role (IAM propagation)'
      continue
    fi
    cat "$answer" >&2
    exit 1
  fi
  IFS=$'\t' read -r task refused <<<"$started"
  if [ -z "$task" ] || [ "$task" = None ]; then
    case "$refused" in
      *'Capacity is unavailable'*) again "Fargate refused the start ($refused)"; continue ;;
    esac
    printf 'FAIL pre-deploy: %s did not start: %s\n' "$TASK_DEFINITION" "${refused:-no task and no reason}" >&2
    exit 1
  fi
  printf 'pre-deploy: %s started (task %s)\n' "$TASK_DEFINITION" "${task##*/}"
  # Until it runs: PROVISIONING, PENDING and ACTIVATING run no container yet, but for one a later one waits on: a
  # container that already exited non-zero leaves the task PENDING for good when the next waits for its SUCCESS
  # (aws-apply 2026-12-20: the migrate container's VersionMissing read as 60 minutes PENDING), so it fails now.
  asked=$SECONDS
  while :; do
    # shellcheck disable=SC2016 # the backticks are JMESPath literals for the AWS CLI, not a command substitution
    status="$(aws ecs describe-tasks --region "$REGION" --cluster "$CLUSTER" --tasks "$task" \
      --query '[tasks[0].lastStatus, tasks[0].stopCode, join(`,`, tasks[0].containers[?exitCode != null && exitCode != `0`].name)]' \
      --output text)"
    IFS=$'\t' read -r status stop exited <<<"$status"
    if [ -n "$exited" ] && [ "$status" != STOPPED ]; then
      aws ecs stop-task --region "$REGION" --cluster "$CLUSTER" --task "$task" \
        --reason "a container exited non-zero before the task ran; pre-deploy fails the apply" >/dev/null
      printf 'FAIL pre-deploy: %s (task %s) is %s, but its containers %s exited non-zero; their log streams are in the platform log group\n' \
        "$TASK_DEFINITION" "${task##*/}" "$status" "$exited" >&2
      exit 1
    fi
    case "$status" in PROVISIONING | PENDING | ACTIVATING) ;; *) break ;; esac
    ((SECONDS - asked >= start_timeout)) && break
    sleep 15
  done
  case "$status" in
    PROVISIONING | PENDING | ACTIVATING)
      aws ecs stop-task --region "$REGION" --cluster "$CLUSTER" --task "$task" \
        --reason "not RUNNING within ${start_timeout} s; pre-deploy starts it again" >/dev/null
      again "task ${task##*/} was still $status after $start_timeout s (stopped)"
      continue
      ;;
  esac
  if [ "$stop" = TaskFailedToStart ]; then
    again "task ${task##*/} failed to start"
    continue
  fi
  break
done

# Poll until the task has stopped, within the declared wait (the CLI's own waiter gives up after 10 minutes).
while :; do
  status="$(aws ecs describe-tasks --region "$REGION" --cluster "$CLUSTER" --tasks "$task" \
    --query 'tasks[0].lastStatus' --output text)"
  [ "$status" = STOPPED ] && break
  if ((SECONDS >= deadline)); then
    printf 'FAIL pre-deploy: %s (task %s) is still %s after %s minutes; it keeps running, and the next apply waits for its lock\n' \
      "$TASK_DEFINITION" "${task##*/}" "$status" "$WAIT_MINUTES" >&2
    exit 1
  fi
  sleep 15
done

# Every container exited 0. A container that never started (its dependency failed) has no exit code.
# shellcheck disable=SC2016 # the backticks are a JMESPath literal (`0`) for the AWS CLI, not a command substitution
failed="$(aws ecs describe-tasks --region "$REGION" --cluster "$CLUSTER" --tasks "$task" \
  --query 'tasks[0].containers[?exitCode!=`0`].[name, exitCode]' --output text)"
if [ -n "$failed" ]; then
  stop="$(aws ecs describe-tasks --region "$REGION" --cluster "$CLUSTER" --tasks "$task" \
    --query 'tasks[0].stopCode' --output text)"
  printf 'FAIL pre-deploy: %s (task %s, %s) has containers that did not exit 0:\n%s\nTheir log streams are in the platform log group.\n' \
    "$TASK_DEFINITION" "${task##*/}" "$stop" "$failed" >&2
  exit 2
fi
printf 'pre-deploy: %s exited 0 in every container (task %s)\n' "$TASK_DEFINITION" "${task##*/}"
