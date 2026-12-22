#!/usr/bin/env bash
# The workflows keep the repository's rules (check-workflow-policy.sh), and the launch gate asks for the checks the
# workflows report. The gate (tools/github/main-launch-gate.json, off until launch day) names its required contexts by
# hand: one no workflow reports would leave every pull request waiting, and one left out would let a red check merge.
# The settings that hold an attacker or a bill back are stated here a second time on purpose: loosening one takes an
# edit in two places, so it is never a side effect of another change.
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


def load(name):
    return json.loads(Path("tools/github", name).read_text(encoding="utf-8"))


required(load("actions-policy.json") == {"enabled": True, "allowed_actions": "selected", "sha_pinning_required": True},
         "only listed Actions run, pinned by commit")
required(load("workflow-permissions.json") == {"default_workflow_permissions": "read", "can_approve_pull_request_reviews": False},
         "a workflow's token reads and approves nothing")
required(load("fork-pr-approval.json") == {"approval_policy": "all_external_contributors"}, "a fork's workflow waits for approval")
budgets = load("billing-budget-policy.json")["required_budgets"]
required({b["budget_product_sku"] for b in budgets} == {"actions", "actions_cache_storage"}
         and all(b["budget_amount"] == 0 and b["prevent_further_usage"] is True for b in budgets),
         "Actions and cache storage stop at USD 0")
# The maintainer and the hosted Renovate app may push branches; nobody bypasses main's rules or creates tags.
firewall = "non-main-branch-firewall.json"
for name, target, bypass, rules in (
    ("main-ruleset.json", "branch", set(), {"deletion", "non_fast_forward", "required_linear_history"}),
    ("main-launch-gate.json", "branch", set(), {"pull_request", "required_status_checks", "merge_queue"}),
    ("tag-firewall.json", "tag", set(), {"creation"}),
    (firewall, "branch", {(253390842, "User"), (2740, "Integration")}, {"creation", "update"}),
):
    ruleset = load(name)
    required(ruleset["target"] == target and {rule["type"] for rule in ruleset["rules"]} == rules, f"{name}: its rules changed")
    required({(a["actor_id"], a["actor_type"]) for a in ruleset["bypass_actors"]} == bypass, f"{name}: who may bypass it changed")
    required(ruleset["enforcement"] == "active" or name == "main-launch-gate.json", f"{name} is not active")
    refs = ruleset["conditions"]["ref_name"]
    required(refs["include"] == (["~DEFAULT_BRANCH"] if name.startswith("main-") else ["~ALL"])
             and refs["exclude"] == (["~DEFAULT_BRANCH", "refs/heads/gh-readonly-queue/main/**"] if name == firewall else []),
             f"{name}: the refs it covers changed")

gate = {rule["type"]: rule.get("parameters") for rule in load("main-launch-gate.json")["rules"]}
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
checks = gate["required_status_checks"]["required_status_checks"]
required(all(check["integration_id"] == 15368 for check in checks), "a required check comes from GitHub Actions (15368) only")
asked = {check["context"] for check in checks}
required(asked == reported, f"the launch gate asks for {sorted(asked)}; the workflows report {sorted(reported)}")
print("OK public-github-policy")
PY
