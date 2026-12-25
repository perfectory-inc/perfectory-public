"""A task start Fargate refuses, or one that does not reach RUNNING in time, is asked again after a growing wait, by the
contract's one rule (ecs.task_start; coordinator 2026-12-20, after a migrate task PENDING for 60 minutes failed
aws-apply and the check task was refused, "Capacity is unavailable at this time").

The three readers of the rule hold its values: dagster.yaml's run monitoring, the launcher's Retry in check.tf, and
pre-deploy.sh, which runs here against a fake `aws` (and a `sleep` that only records its wait).
"""

from __future__ import annotations

import datetime
import json
import os
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

import aws_stack

START = aws_stack.contract()["ecs"]["task_start"]
PLATFORM = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = aws_stack.BASE / "pre-deploy.sh"
TASK = "arn:aws:ecs:ap-northeast-2:000000000000:task/synthetic/{}"
# A fake `aws`: records each subcommand; list-tasks answers the tasks of LEFT (its JSON is describe-tasks' answer to a
# call without a query), and stop-task records the task too; run-task answers the next line of STARTS, the start's poll the next of STATES;
# the task then has stopped with every container exited 0, or with FAILED's containers not.
FAKE_AWS = """#!/usr/bin/env bash
query=""; previous=""; stopped=""
for word in "$@"; do
  [ "$previous" = --query ] && query="$word"
  [ "$2" = stop-task ] && [ "$previous" = --task ] && [ "${word#*left}" != "$word" ] && stopped=" ${word##*/}"
  previous="$word"
done
echo "$2$stopped" >> "$CALLS"
next() { head -n 1 "$1"; tail -n +2 "$1" > "$1.next"; mv "$1.next" "$1"; }
case "$2" in
  list-tasks) [ -s "$LEFT" ] && echo "arn:left"; true ;;
  run-task) next "$STARTS" ;;
  describe-tasks)
    case "$query" in
      '') cat "$LEFT" ;;
      *lastStatus,*) next "$STATES" ;;
      'tasks[0].lastStatus') echo STOPPED ;;
      *exitCode*) [ -z "${FAILED:-}" ] || printf '%s\n' "$FAILED" ;;
      *) echo None ;;
    esac ;;
esac
"""
FAKE_SLEEP = """#!/usr/bin/env bash
echo "sleep $1" >> "$CALLS"
"""


class OneRule(unittest.TestCase):
    def test_dagster_fails_a_run_that_does_not_start_in_the_rule_s_time(self) -> None:
        text = (PLATFORM / "orchestration" / "deploy" / "dagster.yaml").read_text(encoding="utf-8")
        self.assertEqual(int(re.search(r"start_timeout_seconds: (\d+)", text).group(1)), START["timeout_seconds"])

    def test_the_launcher_asks_a_refused_check_task_again_by_the_rule(self) -> None:
        text = (aws_stack.STACK / "check.tf").read_text(encoding="utf-8")
        self.assertEqual(text.count("Retry = local.task_start_retry"), 2, "the check task and the load instances")
        for field in ("first_seconds", "rate", "max_seconds", "attempts"):
            self.assertIn(f"local.contract.ecs.task_start.backoff.{field}", text)


class PreDeploy(unittest.TestCase):
    def run_script(self, starts: list[str], states: list[str], failed: str = "",
                   left: list[dict] | None = None) -> tuple[int, list[str], str]:
        bash = shutil.which("bash")
        if bash is None or shutil.which("python3") is None:
            self.skipTest("no bash and python3 here")
        with tempfile.TemporaryDirectory() as directory:
            work = pathlib.Path(directory)
            for name, text in (("aws", FAKE_AWS), ("sleep", FAKE_SLEEP)):
                (work / name).write_text(text, encoding="utf-8", newline="\n")
                (work / name).chmod(0o755)
            for name, lines in (("starts", starts), ("states", states)):
                (work / name).write_text("".join(f"{line}\n" for line in lines), encoding="utf-8", newline="\n")
            (work / "left").write_text(json.dumps({"tasks": left}) if left else "", encoding="utf-8")
            env = {**os.environ, "PATH": f"{work}{os.pathsep}{os.environ['PATH']}", "CALLS": str(work / "calls"),
                   "LEFT": str(work / "left"), "STARTS": str(work / "starts"), "STATES": str(work / "states"), "REGION": "ap-northeast-2",
                   "CLUSTER": "synthetic", "SUBNETS": "subnet-a", "SECURITY_GROUP": "sg-a",
                   "TASK_DEFINITION": "synthetic-migrate:1", "WAIT_MINUTES": "60", "FAILED": failed}
            done = subprocess.run([bash, str(SCRIPT)], env=env, capture_output=True, text=True, check=False)
            first, *calls = (work / "calls").read_text(encoding="utf-8").splitlines()
            self.assertEqual(first, "list-tasks")
            return done.returncode, calls, done.stderr

    def test_only_an_earlier_rollout_s_dead_task_is_stopped_before_the_step_starts(self) -> None:
        def task(name: str, minutes: int, status: str, code: int | None) -> dict:
            made = datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(minutes=minutes)
            exited = {} if code is None else {"exitCode": code}
            return {"taskArn": TASK.format(name), "createdAt": made.isoformat(), "lastStatus": status,
                    "containers": [{"name": "migrate", **exited}, {"name": "finalize"}]}
        code, calls, stderr = self.run_script(
            [f"{TASK.format('t1')}\t"], ["RUNNING\tNone"],
            left=[task("left-dead", 5000, "PENDING", 1), task("left-this-rollout", 5, "PENDING", 1),
                  task("left-running", 5000, "RUNNING", 1), task("left-starting", 5000, "PENDING", None)])
        self.assertEqual(code, 0, stderr)
        self.assertEqual(calls[:3], ["describe-tasks", "stop-task left-dead", "run-task"])

    def test_a_start_fargate_refuses_is_asked_again_after_the_first_wait(self) -> None:
        code, calls, _ = self.run_script(
            ["None\tCapacity is unavailable at this time. Please try again later or in a different availability zone",
             f"{TASK.format('t1')}\t"],
            ["RUNNING\tNone"])
        self.assertEqual(code, 0)
        self.assertEqual(calls[:3], ["run-task", f"sleep {START['backoff']['first_seconds']}", "run-task"])

    def test_a_task_that_failed_to_start_is_started_again_with_a_longer_wait(self) -> None:
        backoff = START["backoff"]
        code, calls, _ = self.run_script(
            [f"{TASK.format('t1')}\t", f"{TASK.format('t2')}\t", f"{TASK.format('t3')}\t"],
            ["STOPPED\tTaskFailedToStart", "STOPPED\tTaskFailedToStart", "RUNNING\tNone"])
        self.assertEqual(code, 0)
        waits = [call for call in calls if call.startswith("sleep ")]
        self.assertEqual(waits[:2], [f"sleep {backoff['first_seconds']}",
                                     f"sleep {min(backoff['first_seconds'] * backoff['rate'], backoff['max_seconds'])}"])
        self.assertEqual(calls.count("run-task"), 3)

    def test_a_container_that_already_failed_fails_the_step_though_the_task_is_pending(self) -> None:
        code, calls, stderr = self.run_script([f"{TASK.format('t1')}\t"], ["PENDING\tNone\tmigrate"])
        self.assertEqual(code, 1)
        self.assertEqual(calls, ["run-task", "describe-tasks", "stop-task"])
        self.assertIn("its containers migrate exited non-zero", stderr)

    def test_a_task_that_ran_and_failed_answers_2_so_a_check_s_failure_is_told_from_one_that_did_not_run(self) -> None:
        code, _, stderr = self.run_script([f"{TASK.format('t1')}\t"], ["RUNNING\tNone\t"], failed="apply\t1")
        self.assertEqual(code, 2)
        self.assertIn("has containers that did not exit 0", stderr)

    def test_any_other_refusal_fails_at_once(self) -> None:
        code, calls, stderr = self.run_script(["None\tMISSING"], [])
        self.assertEqual(code, 1)
        self.assertEqual(calls, ["run-task"])
        self.assertIn("did not start: MISSING", stderr)


ROLLBACK = aws_stack.STACK / "service-rollback.sh"
# A fake `aws` for the rollback: two completed deployments, the newer (listed first or not) replaced revision r5.
FAKE_ROLLBACK_AWS = """#!/usr/bin/env bash
echo "$*" >> "$CALLS"
case "$2" in
  list-service-deployments) printf 'arn:d1\\tarn:d2\\n' ;;
  describe-service-deployments) cat <<'JSON'
{"serviceDeployments": [
  {"serviceDeploymentArn": "arn:d1", "createdAt": "2026-12-20T01:00:00+00:00", "sourceServiceRevisions": [{"arn": "arn:r4"}]},
  {"serviceDeploymentArn": "arn:d2", "createdAt": "2026-12-21T01:00:00+09:00", "sourceServiceRevisions": [{"arn": "arn:r5"}]}]}
JSON
  ;;
  describe-service-revisions) echo "arn:aws:ecs:ap-northeast-2:000000000000:task-definition/synthetic-identity:5" ;;
esac
"""


class ServiceRollback(unittest.TestCase):
    def test_the_service_goes_back_to_the_definition_its_newest_deployment_replaced(self) -> None:
        bash = shutil.which("bash")
        if bash is None or shutil.which("python3") is None:
            self.skipTest("no bash and python3 here")
        with tempfile.TemporaryDirectory() as directory:
            work = pathlib.Path(directory)
            (work / "aws").write_text(FAKE_ROLLBACK_AWS, encoding="utf-8", newline="\n")
            (work / "aws").chmod(0o755)
            env = {**os.environ, "PATH": f"{work}{os.pathsep}{os.environ['PATH']}", "CALLS": str(work / "calls"),
                   "REGION": "ap-northeast-2", "CLUSTER": "synthetic", "SERVICE": "synthetic-identity"}
            done = subprocess.run([bash, str(ROLLBACK)], env=env, capture_output=True, text=True, check=False)
            calls = (work / "calls").read_text(encoding="utf-8").splitlines()
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("--service-deployment-arns arn:d1 arn:d2", calls[1])
        self.assertIn("--service-revision-arns arn:r5", calls[2])
        self.assertIn("--task-definition arn:aws:ecs:ap-northeast-2:000000000000:task-definition/synthetic-identity:5", calls[3])
        self.assertTrue(calls[4].startswith("ecs wait services-stable"))


if __name__ == "__main__":
    unittest.main()
