#!/usr/bin/env bash
# Proves every-output-has-a-running-producer.sh refuses what it claims to refuse: an output whose only
# producer, a host job, is switched off; one whose only producer is deleted; one whose only AWS lane is
# paused; a known gap without an owner; and a known gap that has a running producer again. And that
# --shrink drops only the healed gaps.
set -euo pipefail
cd "$(dirname "$0")/../.."

checker="$(pwd -P)/scripts/guard/every-output-has-a-running-producer.sh"
python_checker="$(pwd -P)/scripts/guard/every-output-has-a-running-producer.py"
definitions="platforms/foundation-platform/definitions"
jobs="platforms/foundation-platform/orchestration/jobs.v1.json"
contract="platforms/foundation-platform/config/aws-platform.contract.json"
baseline="tools/ci/outputs-without-a-producer.baseline.json"
test_root="$(mktemp -d)"
# Git Bash on Windows: one spelling of the path that bash and Python both read the same way.
if command -v cygpath >/dev/null 2>&1; then test_root="$(cygpath -m "$test_root")"; fi
cleanup() {
  case "${test_root:-}" in
    /tmp/*|/var/tmp/*|[A-Za-z]:/*) rm -rf -- "$test_root" ;;
    *) echo "FAIL every-output-has-a-running-producer-self-test: unsafe temp path" >&2 ;;
  esac
}
trap cleanup EXIT

py() { if command -v python3 >/dev/null 2>&1; then python3 "$@"; else python "$@"; fi; }

# A copy of the real definitions, job list, contract and gaps with one edit. The edited producers are
# picked by what they are (the sole running producer of some output, host or AWS), never by name.
fixture() {
  local name="$1" edit="$2"
  local root="$test_root/$name"
  mkdir -p "$root/$definitions" "$root/$(dirname "$jobs")" "$root/$(dirname "$contract")" "$root/$(dirname "$baseline")"
  cp "$definitions"/*.definition.json "$root/$definitions/"
  cp "$contract" "$root/$contract"
  cp "$baseline" "$root/$baseline"
  py - "$python_checker" "$jobs" "$root" "$edit" <<'PY'
import importlib.util, json, sys
from pathlib import Path
checker, jobs_path, root, edit = sys.argv[1:]
spec = importlib.util.spec_from_file_location("checker", checker)
guard = importlib.util.module_from_spec(spec)
spec.loader.exec_module(guard)
root = Path(root)
jobs = json.loads(open(jobs_path, encoding="utf-8").read())
contract_path = root / guard.CONTRACT
contract = json.loads(contract_path.read_text(encoding="utf-8"))
lanes = contract["collect"]["lanes"]
baseline_path = root / guard.BASELINE
baseline = json.loads(baseline_path.read_text(encoding="utf-8"))


def write_jobs():
    (root / guard.JOBS).write_text(json.dumps(jobs, ensure_ascii=False), encoding="utf-8")


write_jobs()
carried = guard.producers(root)
known = {entry["output"] for entry in baseline["gaps"]}


def sole(where):
    """(output, job) of the first output not a gap whose one running producer is a host job (or an AWS lane)."""
    for output, edges in guard.outputs(root, carried).items():
        running = {job for edge in edges for job, runs in carried.get(edge, []) if runs}
        if output in known or len(running) != 1:
            continue
        job = next(iter(running))
        if (where == "host") == (job not in lanes):
            return output, job
    raise SystemExit(f"no output has a sole running {where} producer to edit")


every = jobs["jobs"] + jobs["aws_jobs"]
if edit == "switch-off":
    _, job = sole("host")
    next(entry for entry in every if entry["id"] == job)["enabled"] = False
elif edit == "delete":
    _, job = sole("host")
    jobs["jobs"] = [entry for entry in jobs["jobs"] if entry["id"] != job]
elif edit == "pause":
    _, job = sole("aws")
    lanes[job]["paused"] = True
elif edit == "no-owner":
    baseline["gaps"][0]["owner"] = " "
elif edit == "healed":
    output, _ = sole("host")
    baseline["gaps"].append({"output": output, "owner": "o", "reason": "r"})
write_jobs()
contract_path.write_text(json.dumps(contract, ensure_ascii=False), encoding="utf-8")
baseline_path.write_text(json.dumps(baseline, ensure_ascii=False), encoding="utf-8")
PY
  printf '%s' "$root"
}

expect_rejected() {
  if bash "$checker" "$1" >/dev/null 2>&1; then
    echo "FAIL every-output-has-a-running-producer-self-test: accepted forbidden fixture ($2)" >&2
    exit 1
  fi
}

bash "$checker" "$(pwd -P)" >/dev/null || {
  echo "FAIL every-output-has-a-running-producer-self-test: rejected the real definitions" >&2
  exit 1
}

# The unedited copy passes, so every refusal below is the edit's, not a broken fixture's.
bash "$checker" "$(fixture copy none)" >/dev/null || {
  echo "FAIL every-output-has-a-running-producer-self-test: rejected an unedited copy" >&2
  exit 1
}

expect_rejected "$(fixture off switch-off)" "유일한 생산자인 호스트 작업을 끈다"
expect_rejected "$(fixture gone delete)" "유일한 생산자인 호스트 작업을 지운다"
expect_rejected "$(fixture paused pause)" "유일한 생산자인 AWS 레인을 멈춘다"
expect_rejected "$(fixture owner no-owner)" "담당자 없는 빈칸"
expect_rejected "$(fixture healed healed)" "생산자가 도는데 빈칸 목록에 남았다"

# --shrink drops the healed gap and nothing else, and the result passes.
healed="$(fixture shrink healed)"
before="$(py -c 'import json,sys; print(len(json.load(open(sys.argv[1], encoding="utf-8"))["gaps"]))' "$healed/$baseline")"
py "$python_checker" "$healed" --shrink >/dev/null
after="$(py -c 'import json,sys; print(len(json.load(open(sys.argv[1], encoding="utf-8"))["gaps"]))' "$healed/$baseline")"
if [ "$after" -ne "$((before - 1))" ]; then
  echo "FAIL every-output-has-a-running-producer-self-test: --shrink kept $after of $before, not one fewer" >&2
  exit 1
fi

echo "OK every-output-has-a-running-producer-self-test"
