#!/usr/bin/env python3
"""Reads every public service once a deploy has finished (edge-probe-after-deploy.yml), with the edge probe's own Lambda
(infra/aws/edge-probe.tf), and tells the alarm topic what the deploy may have broken.

Two things are told apart, because on 2026-12-22 a deploy broke the probe itself and every service was well:
- the probe did not finish (its code died, or the call failed): nobody watches, and no service is said to be down;
- a service fails that was not failing when the deploy began (its alarm says since when). One that already was is only
  written in the run's summary: another deploy's, or its owner's.
A read that found either is made once more, and only what the second read also finds is told.

This is its own workflow, so what it finds never changes a deploy's result: a red aws-apply is no deploy in the audit
trail and holds back a password change. It keeps no state: CloudWatch's alarms do.
"""

from __future__ import annotations

import datetime
import json
import os
import subprocess
import sys
import tempfile
import time
from argparse import Namespace
from pathlib import Path

import ci_alert

RETRY_SECONDS = 30


def aws(*args: str) -> dict | None:
    """The AWS CLI's answer, or None when the call failed. One try: a second invocation is `verdict`'s to make."""
    result = subprocess.run(["aws", *args, "--output", "json"], capture_output=True, text=True, encoding="utf-8",
                            check=False, env={**os.environ, "AWS_MAX_ATTEMPTS": "1"})
    if result.returncode != 0:
        print(f"aws {' '.join(args[:2])}: {ci_alert.redact(result.stderr).strip()[-300:]}", file=sys.stderr)
        return None
    return json.loads(result.stdout)


def read(contract: dict, call=aws) -> list[str] | None:
    """The services one run of the probe finds failing; None when the probe did not finish."""
    with tempfile.TemporaryDirectory() as directory:
        answer = Path(directory) / "answer.json"
        done = call("lambda", "invoke", "--region", contract["region"],
                    "--function-name", f"{contract['tags']['project']}-edge-probe",
                    "--cli-read-timeout", str(contract["edge_probe"]["timeout_seconds"] + 10), str(answer))
        if done is None or "FunctionError" in done:
            return None
        body = json.loads(answer.read_text(encoding="utf-8"))
    # A run that read nothing watches nothing, as its heartbeat alarm says too.
    return body["failed"] if body["probed"] else None


def alarm_name(contract: dict, service: str) -> str:
    """The service's alarm (infra/aws/edge-probe.tf edge_probe_service)."""
    return f"{contract['tags']['project']}-edge-probe-{service.replace('.', '-')}"


def failing_since_before(contract: dict, started: str, call=aws) -> set[str]:
    """The probe's alarms in ALARM since before the deploy began. None readable: every failure is told as new."""
    began = datetime.datetime.fromisoformat(started)
    found = call("cloudwatch", "describe-alarms", "--region", contract["region"], "--state-value", "ALARM",
                 "--alarm-types", "MetricAlarm", "--alarm-name-prefix", alarm_name(contract, "")) or {}
    return {alarm["AlarmName"] for alarm in found.get("MetricAlarms", [])
            if datetime.datetime.fromisoformat(alarm["StateTransitionedTimestamp"]) < began}


def verdict(contract: dict, before: set[str], read_once, wait=time.sleep) -> tuple[list[str] | None, list[str]]:
    """(the services newly failing, or None: the probe did not finish; the ones that already were)."""
    def new(failed):
        return [service for service in failed if alarm_name(contract, service) not in before]

    first = read_once()
    if first is not None and not new(first):
        return [], first
    wait(RETRY_SECONDS)
    second = read_once()
    if second is None:
        return None, []
    # A first read that did not finish names no service, so the second's stand alone.
    return ([service for service in new(second) if first is None or service in first],
            [service for service in second if alarm_name(contract, service) in before])


def message(deploy: str, url: str, new: list[str] | None) -> tuple[str, str] | None:
    if new is None:
        return (f":warning: 감시 못 함: `{deploy}` 배포 뒤 공개 서비스를 재지 못했습니다",
                f"감시 프로그램이 끝까지 돌지 못했습니다. 서비스가 고장 났다는 뜻이 아니라, 고장 나도 알 수 없다는 뜻입니다. {url}")
    if new:
        return (f":rotating_light: 서비스 고장: `{deploy}` 배포 뒤 {', '.join(new)}",
                f"배포를 시작할 때는 고장이 아니었고, 배포 뒤 다시 재도 실패했습니다. {url}")
    return None


def main() -> int:
    contract = json.loads(ci_alert.CONTRACT.read_text(encoding="utf-8"))
    deploy, url = os.environ["DEPLOY"], os.environ["DEPLOY_URL"]
    new, old = verdict(contract, failing_since_before(contract, os.environ["DEPLOY_STARTED"]), lambda: read(contract))
    told = message(deploy, url, new)
    lines = [told[0] if told else f"`{deploy}` 배포 뒤 새로 고장 난 공개 서비스가 없습니다."]
    if old:
        lines.append(f"배포 전부터 고장: {', '.join(old)}")
    print("\n".join(lines), flush=True)
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as out:
        out.write("\n\n".join(lines) + "\n")
    if told is None:
        return 0
    ci_alert.publish(Namespace(title=told[0], description=told[1]))
    return 1


if __name__ == "__main__":
    sys.exit(main())
