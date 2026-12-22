#!/usr/bin/env bash
# The workflows keep the repository's rules (check-workflow-policy.sh), and the launch gate asks for the checks the
# workflows report. The gate (tools/github/main-launch-gate.json, off until launch day) names its required contexts by
# hand: one no workflow reports would leave every pull request waiting, and one left out would let a red check merge.
set -euo pipefail
cd "$(dirname "$0")/../.."
bash scripts/guard/check-workflow-policy.sh .github/workflows tools/github/selected-actions.json
python3 - <<'PY'
import json
import re
from pathlib import Path


def required(condition, message):
    if not condition:
        raise SystemExit(f"FAIL public-github-policy: {message}")


gate = {rule["type"]: rule.get("parameters") for rule in json.loads(Path("tools/github/main-launch-gate.json").read_text(encoding="utf-8"))["rules"]}
scope = json.loads(Path("tools/ci/change-scope.json").read_text(encoding="utf-8"))
reported = set()
for workflow in sorted(set(scope["workflows"]) | set(scope["unscoped"])):
    text = Path(".github/workflows", workflow).read_text(encoding="utf-8")
    events = re.search(r"^on:\n(.*?)^\S", text, re.S | re.M).group(1)
    if not re.search(r"^  pull_request:", events, re.M):
        continue
    required(re.search(r"^  merge_group:", events, re.M), f"{workflow}: a required workflow also runs in the merge queue (merge_group)")
    names = re.findall(r"^    name: (required/\S+)\s*$", text, re.M)
    required(len(names) == 1, f"{workflow}: a required workflow has exactly one required/* job, found {names}")
    reported.update(names)
asked = {check["context"] for check in gate["required_status_checks"]["required_status_checks"]}
required(asked == reported, f"the launch gate asks for {sorted(asked)}; the workflows report {sorted(reported)}")
print("OK public-github-policy")
PY
