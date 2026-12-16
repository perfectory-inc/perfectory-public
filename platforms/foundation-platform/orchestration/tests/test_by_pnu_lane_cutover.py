"""The supervised cut-over of pack-only lanes (scripts/ops/by-pnu-lane-cutover.sh, root ADR-0190, ADR-0193 §6).

It runs each lane's Gold, the parity with the bundle, bake, equality, latency, publish and
monitor-sample through the granted operator script, waits for each, stops at the first failure,
records every step and never starts beside Spark; no time of day refuses a step (root ADR-0435). The fake
systemd-run of the operator's harness records each unit and fails the ones FAKE_FAIL names.
"""

import datetime
import json
import os
import pathlib
import shutil
import subprocess
import sys
import unittest

from test_by_pnu_pack_operator import CONTRACT, PLATFORM, OperatorHarness

sys.path.insert(0, str(PLATFORM / "infra/lakehouse/spark/jobs"))
sys.path.insert(0, str(PLATFORM / "orchestration/dags"))
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import platform_contracts  # noqa: E402
import by_pnu_kinds  # noqa: E402
import moved_off  # noqa: E402

# A lane whose Gold the host rebuilds in its own job and whose parity with a bundle is not declared. The
# unit price lane, this file's lane until 2026-12-16, bakes on AWS now (W129); no lane that is not a kind
# is left on the host.
LANE = "parcel-ownership"
# The host's cutover reads its release's job list; its rules stand until the host-removal PR (moved_off).
# The lane's own Gold job is on, as before its build moved to AWS: the state a cut-over starts from.
JOBS = [{**job, "enabled": True} if job["systemd_service"] == f"foundation-gold-lane-rebuild@{LANE}.service" else job
        for job in moved_off.switched_on_again(
            json.loads((PLATFORM / "orchestration/jobs.v1.json").read_text(encoding="utf-8")))["jobs"]]



def host_cut_lanes():
    """The lanes the host cuts over: not one whose Gold is in the Lakekeeper catalog with no host build of it, which
    an AWS lane builds (root ADR-0193 addendum 2026-12-16)."""
    lakekeeper = set(json.loads((PLATFORM / "config/lakekeeper-declaration.v1.json").read_text(encoding="utf-8"))["tables"])
    services = {job["systemd_service"] for job in JOBS}
    return [lane for lane in CONTRACT["by_pnu_lanes"] if by_pnu_kinds.lane_fields(lane)["gold_table"] not in lakekeeper
            or f"foundation-gold-versions@{lane}.service" in services]


def at(hour, minute=0):
    return str(int(datetime.datetime(2026, 10, 13, hour, minute, tzinfo=datetime.timezone.utc).timestamp()))


# Any hour: no step waits for a time of day (root ADR-0435).
NIGHT = at(22)


def untimed_lanes():
    """The lanes whose own Gold job never ran as its unit: their gold step is bounded by the unit's limit."""
    unmeasured = {job["systemd_service"] for job in JOBS
                  if (job.get("per_run_cap") or {}).get("measured_run_seconds", 0) is None}
    return [lane for lane in CONTRACT["by_pnu_lanes"]
            if f"foundation-gold-lane-rebuild@{lane}.service" in unmeasured and "host" in CONTRACT["by_pnu_lanes"][lane]
            and not CONTRACT["by_pnu_lanes"][lane].get("first_publish_waits_for_history")]


# The verify step's edge probe (root ADR-0435): the runner calls it with a clean environment, so the
# stand-in records into a path written into it. FAIL in the stand-in's directory makes it fail.
FAKE_PROBE = r'''#!/usr/bin/env python3
import json, os, pathlib, sys
here = pathlib.Path(__file__).resolve().parent
samples = {name: value for name, value in os.environ.items() if name.endswith("_MONITOR_SAMPLE_PATH")}
with open(here / "probe.jsonl", "a", encoding="utf-8") as log:
    claims = here.parent / "capacity"
    log.write(json.dumps({"args": sys.argv[1:], "samples": samples,
                          "claims": sorted(os.listdir(claims)) if claims.is_dir() else []}) + "\n")
if (here / "FAIL").exists():
    sys.exit("by-pnu-edge-probe: 1 failures (root ADR-0327): GET answered 404")
print("by-pnu-edge-probe: every lane served")
'''


# The inputs step's readiness check (root ADR-0471) reads the catalog; the stand-in records the Gold
# table it was asked about and answers `waiting` (exit 75) while WAITING sits beside it.
FAKE_INPUT_READINESS = r'''#!/usr/bin/env python3
import pathlib, sys
here = pathlib.Path(__file__).resolve().parent
with open(here / "inputs.log", "a", encoding="utf-8") as log:
    log.write(sys.argv[1] + "\n")
if (here / "WAITING").exists():
    print(f"waiting {sys.argv[1]}: 1 of the 2 inputs its planner requires not loaded yet: silver.x")
    sys.exit(75)
print(f"ready {sys.argv[1]}: the 2 inputs its planner requires exist")
'''


class LaneCutover(OperatorHarness):
    def setUp(self):
        super().setUp()
        listing = self.release / "orchestration/jobs.v1.json"
        listing.write_text(json.dumps({**json.loads(listing.read_text(encoding="utf-8")), "jobs": JOBS}), encoding="utf-8")
        self.env["FOUNDATION_CUTOVER_POLL_SECONDS"] = "0"
        self.probe = self.root / "probe"
        self.probe.mkdir()
        (self.probe / "by-pnu-edge-probe.py").write_text(FAKE_PROBE)
        self.env["FOUNDATION_CUTOVER_EDGE_PROBE"] = str(self.probe / "by-pnu-edge-probe.py")
        self.env["FOUNDATION_CUTOVER_VERIFY_PAUSE_SECONDS"] = "0"
        (self.probe / "gold_input_readiness.py").write_text(FAKE_INPUT_READINESS)
        self.env["FOUNDATION_CUTOVER_INPUT_READINESS"] = str(self.probe / "gold_input_readiness.py")

    def probes(self):
        path = self.probe / "probe.jsonl"
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

    def runner(self, *args, now=NIGHT, **env):
        """The release's runner, as the cut-over unit runs it (root, no sudo)."""
        result = subprocess.run(["bash", str(self.release / "scripts/ops/by-pnu-lane-cutover.sh"), *args],
                                env={**self.env, "FOUNDATION_CUTOVER_NOW": now, **env},
                                capture_output=True, text=True, timeout=120)
        calls = [json.loads(line) for line in self.log.read_text().splitlines()] if self.log.exists() else []
        return result, calls

    def gates_ready(self, lane=LANE):
        # What bake, equality and latency leave behind for the steps after them (their units are fakes).
        work = self.work(lane)
        (work / "equality.json").write_text(json.dumps({"passed": True}))
        (work / "latency.json").write_text(json.dumps({"passed": True}))
        return work

    def mark_cut_over(self, *lanes):
        """Write each lane's monitor sample where monitor-sample would: its own file, or the kinds' one
        file a line each (root ADR-0193 §9)."""
        for lane in lanes:
            path = self.etc / f"{by_pnu_kinds.lane_fields(lane)['monitor_group']}.env"
            with open(path, "a", encoding="utf-8") as handle:
                handle.write(f"FOUNDATION_PLATFORM_{lane.replace('-', '_').upper()}_BY_PNU_SERVING_MONITOR_SAMPLE_PATH=/x\n")

    def evidence(self):
        (path,) = (self.bake / "cutover").glob("*.jsonl")
        return [json.loads(line) for line in path.read_text().splitlines()]

    def test_the_operator_starts_one_root_unit_that_runs_the_release_runner(self):
        result, calls = self.run_operator(LANE, "cutover", "1")
        self.assertEqual(result.returncode, 0, result.stderr)
        args, env, props = self.unit(calls)
        self.assertIn("--unit=foundation-by-pnu-lane-cutover-g1", args)
        self.assertNotIn("--wait", args)
        self.assertFalse([prop for prop in props if prop.startswith("User=")], props)
        self.assertEqual(args[-3:], [str((self.release / "scripts/ops/by-pnu-lane-cutover.sh").resolve()), LANE, "1"])
        self.assertIn(f"StandardOutput=append:{self.bake}/cutover/logs/cutover-g1.log", props)
        # One cut-over at a time.
        self.log.unlink()
        result, calls = self.run_operator("lanes", "cutover", "1", active=["foundation-by-pnu-lane-cutover-g1"])
        self.assertEqual(result.returncode, 75, result.stderr)
        self.assertEqual(calls, [])

    def test_the_operator_takes_only_a_lane_or_lanes_a_generation_and_dry_run(self):
        for args in (("lanes", "bake", "1"), (LANE, "cutover"), (LANE, "cutover", "0"), (LANE, "cutover", "1;id"),
                     (LANE, "cutover", "1", "--force"), (LANE, "cutover", "1", "--dry-run", "x"),
                     ("parcel", "cutover", "1"), ("nope", "cutover", "1")):
            with self.subTest(args=args):
                result, calls = self.run_operator(*args)
                self.assertEqual(result.returncode, 64, result.stderr)
                self.assertEqual(calls, [])

    def test_a_lane_gold_rebuild_is_its_own_table_and_waits_only_for_the_runner(self):
        import gold_rebuild  # noqa: PLC0415 -- beside by_pnu_kinds on the path

        unit = gold_rebuild.load_contract()["tables"][by_pnu_kinds.lane_fields(LANE)["gold_table"]]["unit"]
        result, calls = self.run_operator(LANE, "gold-rebuild")
        self.assertEqual(result.returncode, 0, result.stderr)
        args, _, _ = self.unit(calls)
        # Only the lane's table, only when an input moved: no `all`, no --unconditional.
        self.assertEqual(args[-2:], [str(self.release.resolve() / "scripts/ops/gold-panel-rebuild.sh"), unit])
        self.assertIn("--no-block", args)
        self.log.unlink()
        result, calls = self.run_operator(LANE, "gold-rebuild", FOUNDATION_OPERATOR_WAIT="1")
        self.assertEqual(result.returncode, 0, result.stderr)
        args, _, _ = self.unit(calls)
        self.assertIn("--wait", args)
        self.assertNotIn("--no-block", args)
        # A failed rebuild is the step's failure.
        self.log.unlink()
        result, _ = self.run_operator(LANE, "gold-rebuild", FOUNDATION_OPERATOR_WAIT="1", FAKE_FAIL="gold-panel-rebuild")
        self.assertNotEqual(result.returncode, 0)

    def test_a_cut_over_runs_every_step_in_order_waiting_for_each(self):
        work = self.gates_ready()
        result, calls = self.runner(LANE, "1")
        self.assertEqual(result.returncode, 0, result.stderr)
        units = [next(arg[len("--unit="):] for arg in call["args"] if arg.startswith("--unit="))
                 for call in calls if call["tool"] == "systemd-run"]
        self.assertEqual(units, ["foundation-gold-panel-rebuild-unconditional", f"foundation-{LANE}-pack-bake-g1",
                                 f"foundation-{LANE}-pack-equality-g1", f"foundation-{LANE}-pack-latency-g1",
                                 f"foundation-{LANE}-pack-publish-g1"])
        for call in calls:
            if call["tool"] == "systemd-run":
                self.assertIn("--wait", call["args"])
        # The previews were asked first, the lane's and its latency baseline's.
        previews = [call["args"][0] for call in calls if call["tool"] == "curl"]
        self.assertEqual(len(previews), 2)
        self.assertLess(calls.index(next(c for c in calls if c["tool"] == "curl")),
                        calls.index(next(c for c in calls if c["tool"] == "systemd-run")))
        # The last step switched the lane's monitor on: from now on the lane counts as cut over.
        self.assertIn({"tool": "systemctl", "args": ["enable", "--now", f"foundation-by-pnu-serving-monitor@{LANE}.timer"]},
                      calls)
        self.assertIn(str(work / "equality.json"), (self.etc / f"{by_pnu_kinds.lane_fields(LANE)['monitor_group']}.env").read_text())
        steps = self.evidence()
        self.assertEqual([step["step"] for step in steps],
                         ["history", "inputs", "preview", "gold", "parity", "bake", "equality", "latency", "publish",
                          "monitor-sample", "verify"])
        # The publish is checked the way a user reads it: the lane's Worker at its production hostname,
        # given only this lane's sample (root ADR-0435).
        (probe,) = self.probes()
        # A kind is served by its host lane's Worker (root ADR-0193 §4).
        host = CONTRACT["by_pnu_lanes"][LANE]["host"]
        hostname = CONTRACT[host]["public_hostname"]
        self.assertEqual(probe["args"], ["--base-url", f"https://{hostname}", host.removesuffix("_by_pnu_gateway")])
        self.assertEqual(list(probe["samples"].values()), [str(work / "equality.json")])
        self.assertTrue(all(isinstance(step["seconds"], int) and step["generation"] == 1 for step in steps))
        # A table with no declared parity is never reported as a passed parity.
        parity = next(step for step in steps if step["step"] == "parity")
        import gold_rebuild  # noqa: PLC0415 -- beside by_pnu_kinds on the path

        rebuild = gold_rebuild.load_contract()["tables"][by_pnu_kinds.lane_fields(LANE)["gold_table"]]
        declared = (rebuild.get("pins_from") or {}).get("parity_argument")
        self.assertEqual(parity["outcome"], "passed" if declared else "not-declared")
        # The lane waits for no history (root ADR-0479): never reported as a passed history.
        self.assertEqual(next(step for step in steps if step["step"] == "history")["outcome"], "not-declared")
        self.assertEqual({step["outcome"] for step in steps if step["step"] not in ("parity", "history")}, {"passed"})
        # `lanes` now finds nothing left to cut over and starts nothing.
        self.mark_cut_over(*[lane for lane in CONTRACT["by_pnu_lanes"] if lane != LANE])
        self.log.unlink()
        result, calls = self.runner("lanes", "1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("every lane is cut over already", result.stderr)
        self.assertFalse([call for call in calls if call["tool"] == "systemd-run"])

    def test_a_declared_parity_passes_only_on_a_head_a_full_rebuild_with_parity_committed(self):
        # An incremental commit skips the producer's parity with the bundle (ADR-0193 §6-2), so a
        # head it made was never checked on every PNU: the cut-over must not serve it. The head is
        # read from the rebuild's own run directories, so a head the scheduled kind rebuild made
        # earlier (this run's gold then says "nothing to do", 2026-10-13) passes on its evidence.
        # A section kind of the parcel panel declares its parity with it (the contract's kind_tables).
        import gold_rebuild  # noqa: PLC0415 -- beside by_pnu_kinds on the path

        tables = gold_rebuild.load_contract()["tables"]
        declared = [lane for lane in host_cut_lanes()
                    if ((tables.get(by_pnu_kinds.lane_fields(lane)["gold_table"]) or {}).get("pins_from") or {})
                    .get("parity_argument")]
        if not declared:
            self.skipTest("no lane the host cuts over declares a parity since the section kinds' Gold moved to AWS "
                          "(root ADR-0193 addendum 2026-12-16); the gate leaves with the host cut-over")
        lane = declared[0]
        table = tables[by_pnu_kinds.lane_fields(lane)["gold_table"]]
        unit = table["unit"]
        self.gates_ready(lane)
        state = self.root / "gold-state"
        parity = ["--lane", lane, "--parity-panel-snapshot-id", "999990000000000001"]

        def run(name, mode=None, arguments=parity, disposition="iceberg_overwrite"):
            directory = state / unit / "runs" / name
            directory.mkdir(parents=True)
            (directory / "plan.json").write_text(json.dumps({"producer_arguments": arguments}))
            if mode is not None:  # a run that planned "nothing to do" writes no summary
                (directory / "summary.json").write_text(json.dumps(
                    {"write_disposition": disposition, "rebuild": {"mode": mode}, "row_count": 5}))

        full = ("20261012T230000Z", "full")
        for kind, runs, passes in (
            ("this run committed full", [full], True),
            ("an earlier full head, this run nothing to do", [full, ("20261013T010000Z", None)], True),
            ("a dry run after the full head", [full, ("20261013T010000Z", "full", parity, "validate_only")], True),
            ("an incremental head", [full, ("20261013T010000Z", "incremental")], False),
            ("a full head without the parity argument", [("20261012T230000Z", "full", ["--lane", lane])], False),
            ("no run wrote the table", [("20261013T010000Z", None)], False),
        ):
            with self.subTest(kind=kind):
                shutil.rmtree(state, ignore_errors=True)
                for spec in runs:
                    run(*spec)
                for old in [self.log, *(self.bake / "cutover").glob("*.jsonl")] if (self.bake / "cutover").exists() else [self.log]:
                    if old.exists():
                        old.unlink()
                result, calls = self.runner(lane, "1", FOUNDATION_GOLD_REBUILD_STATE_ROOT=str(state))
                steps = {step["step"]: step for step in self.evidence()}
                if passes:
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.assertEqual(steps["parity"]["outcome"], "passed")
                    self.assertIn("full rebuild", steps["parity"]["reason"])
                else:
                    self.assertEqual(result.returncode, 1, result.stderr)
                    self.assertEqual(steps["parity"]["outcome"], "failed")
                    self.assertNotIn("bake", steps)
                    self.assertFalse([c for c in calls if c["tool"] == "systemd-run" and "pack-bake" in " ".join(c["args"])])
                (self.etc / f"{by_pnu_kinds.lane_fields(lane)['monitor_group']}.env").unlink(missing_ok=True)

    def test_gold_rebuild_of_one_table_is_any_unit_of_the_rebuild_contract(self):
        # The zoning kind's first full build is run and timed outside the scheduled job (ADR-0193 §7).
        contract = json.loads((PLATFORM / "infra/lakehouse/contracts/gold-panel-rebuild.contract.json")
                              .read_text(encoding="utf-8"))
        unit = list(contract["tables"].values())[0]["unit"]
        result, calls = self.run_operator("gold", "rebuild", unit)
        self.assertEqual(result.returncode, 0, result.stderr)
        args, _, _ = self.unit(calls)
        self.assertEqual(args[-2:], [str(self.release.resolve() / "scripts/ops/gold-panel-rebuild.sh"), unit])
        self.log.unlink()
        # The measured run of an input listed under unmeasured_inputs: the same unit, nothing committed.
        result, calls = self.run_operator("gold", "rebuild", unit, "--dry-run")
        self.assertEqual(result.returncode, 0, result.stderr)
        args, _, _ = self.unit(calls)
        self.assertEqual(args[-3:], [str(self.release.resolve() / "scripts/ops/gold-panel-rebuild.sh"), unit, "--dry-run"])
        self.log.unlink()
        for args in (("gold", "rebuild"), ("gold", "rebuild", "all"), ("gold", "rebuild", unit, "x"),
                     ("gold", "rebuild", unit, "--dry-run", "x"), ("gold", "rebuild", "--dry-run"),
                     ("gold", "rebuild", "../x"), ("gold", "bake", "1")):
            with self.subTest(args=args):
                result, calls = self.run_operator(*args)
                self.assertEqual(result.returncode, 64, result.stderr)
                self.assertEqual(calls, [])
        result, calls = self.run_operator("gold", "rebuild", unit, active=["foundation-by-pnu-serving-bake"])
        self.assertEqual(result.returncode, 75, result.stderr)

    def test_the_first_failing_step_stops_the_run_with_its_reason(self):
        self.gates_ready()
        result, calls = self.runner(LANE, "1", FAKE_FAIL="pack-equality")
        self.assertEqual(result.returncode, 1, result.stderr)
        units = [arg for call in calls if call["tool"] == "systemd-run" for arg in call["args"] if arg.startswith("--unit=")]
        self.assertEqual(units[-1], f"--unit=foundation-{LANE}-pack-equality-g1")
        self.assertFalse([call for call in calls if call["tool"] == "systemctl" and call["args"][0] == "enable"])
        last = self.evidence()[-1]
        self.assertEqual((last["step"], last["outcome"]), ("equality", "failed"))
        self.assertIn("equality 1 failed (exit 3)", last["reason"])
        self.assertIn("equality.log", last["reason"])

    def test_a_preview_that_does_not_answer_stops_the_run_before_any_spark(self):
        # 2026-10-13: the unit-price preview answered 521 until its Worker was deployed.
        result, calls = self.runner(LANE, "1", FAKE_CURL_CODE="521")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertFalse([call for call in calls if call["tool"] == "systemd-run"])
        self.assertIn("answers 521", self.evidence()[-1]["reason"])

    def test_spark_running_holds_the_gold_and_the_bake_back(self):
        for unit in ("foundation-map-edit-fold@admin.service", "foundation-gold-panel-rebuild.service",
                     "foundation-parcel-pack-bake-g3.service"):
            with self.subTest(unit=unit):
                if self.log.exists():
                    self.log.unlink()
                for old in (self.bake / "cutover").glob("*.jsonl") if (self.bake / "cutover").exists() else ():
                    old.unlink()
                result, calls = self.runner(LANE, "1", FAKE_ACTIVATING=unit, FOUNDATION_CUTOVER_SPARK_WAIT_MINUTES="0")
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertFalse([call for call in calls if call["tool"] == "systemd-run"])
                last = self.evidence()[-1]
                self.assertEqual(last["step"], "gold")
                self.assertIn(unit, last["reason"])

    def test_a_publish_the_edge_does_not_serve_fails_the_run_after_asking_again(self):
        # Root ADR-0435: the post-publish check is part of the analysis; a lane its first publish left
        # unserved has no earlier manifest to go back to, so the run fails (its unit pages).
        self.gates_ready()
        (self.probe / "FAIL").write_text("")
        result, _ = self.runner(LANE, "1", FOUNDATION_CUTOVER_VERIFY_ATTEMPTS="3")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertEqual(len(self.probes()), 3)
        last = self.evidence()[-1]
        self.assertEqual((last["step"], last["outcome"]), ("verify", "failed"))
        self.assertIn("no earlier manifest to go back to", last["reason"])

    def test_the_pending_lanes_are_those_not_cut_over_in_contract_order(self):
        # A lane whose own Gold job is off is not pending: its gold step would build that Gold under
        # the one rebuild lock anyway (2026-11-12..13 parcel-nearby, four 160-minute timeouts).
        off = {job["systemd_service"] for job in JOBS if not job.get("enabled", True)}
        import gold_rebuild  # noqa: PLC0415 -- beside by_pnu_kinds on the path

        rebuild = gold_rebuild.load_contract()["tables"]

        def own_gold(lane):
            # A Gold the publisher builds is its versions job's (root ADR-0564, ADR-0567).
            table = rebuild.get(by_pnu_kinds.lane_fields(lane)["gold_table"])
            if table is None:
                return f"foundation-gold-versions@{lane}.service"
            return f"foundation-gold-lane-rebuild@{table['unit']}.service"

        host = host_cut_lanes()
        held = {lane for lane in CONTRACT["by_pnu_lanes"] if own_gold(lane) in off or lane not in host}
        self.assertIn("parcel-zoning", held)
        self.assertIn("parcel-regulation-zones", held)
        # parcel-nearby's Gold build moved to AWS with its bake (root ADR-0635 2026-12-10 addendum): its host job is off.
        self.assertIn("parcel-nearby", held)
        result, _ = self.runner("lanes", "--pending")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.split(), [lane for lane in CONTRACT["by_pnu_lanes"] if lane not in held])
        self.mark_cut_over(LANE)
        result, calls = self.runner("lanes", "--pending")
        self.assertEqual(result.stdout.split(), [lane for lane in CONTRACT["by_pnu_lanes"]
                                                 if lane != LANE and lane not in held])
        self.assertFalse([call for call in calls if call["tool"] in ("systemd-run", "curl")])

    def test_the_pending_lanes_say_whether_their_gold_step_takes_the_rebuild_lock(self):
        # Root ADR-0595: the auto-promotion holds a lane behind an owed refresh only on the Gold rebuild
        # lock. The gold step takes it unless the lane's Gold is no table of gold-panel-rebuild's contract,
        # ends with _versions and has a foundation-gold-versions job (a lane in ADR-0564 §6's shadow
        # period, its versions table beside a rebuilt one, still takes it).
        import gold_rebuild  # noqa: PLC0415 -- beside by_pnu_kinds on the path

        rebuild = gold_rebuild.load_contract()["tables"]
        services = {job["systemd_service"] for job in JOBS}
        pending, _ = self.runner("lanes", "--pending")
        result, calls = self.runner("lanes", "--pending-gold-lock")
        self.assertEqual(result.returncode, 0, result.stderr)
        answers = dict(line.split() for line in result.stdout.splitlines())
        self.assertEqual(list(answers), pending.stdout.split())
        for lane, takes in answers.items():
            gold = by_pnu_kinds.lane_fields(lane)["gold_table"]
            own = (gold not in rebuild and platform_contracts.replaced_of(gold) is not None
                   and f"foundation-gold-versions@{lane}.service" in services)
            self.assertEqual(takes, "no" if own else "yes", lane)
        self.assertIn("yes", answers.values())
        self.assertFalse([call for call in calls if call["tool"] in ("systemd-run", "curl")])
        # Every Gold the publisher builds now builds on AWS (root ADR-0635 2026-12-10 addendum), its host job off. With
        # parcel-nearby's host job on again, as before the move, the lane is pending and its gold step takes no lock.
        self.assertNotIn("parcel-nearby", answers)
        path = self.release / "orchestration/jobs.v1.json"
        jobs = json.loads(path.read_text(encoding="utf-8"))
        next(job for job in jobs["jobs"] if job["id"] == "gold_parcel_nearby_rebuild")["enabled"] = True
        path.write_text(json.dumps(jobs), encoding="utf-8")
        result, _ = self.runner("lanes", "--pending-gold-lock")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(dict(line.split() for line in result.stdout.splitlines()).get("parcel-nearby"), "no")

    def test_the_automatic_cut_over_is_root_without_sudo_one_pending_lane_and_pages_on_failure(self):
        # Root ADR-0435: the auto-promotion's start needs no terminal and no request time.
        result, calls = self.run_operator(LANE, "cutover", "1", "--auto", attended=False, flags=False)
        self.assertEqual(result.returncode, 0, result.stderr)
        args, _, props = self.unit(calls)
        self.assertIn("--unit=foundation-by-pnu-lane-cutover-g1", args)
        self.assertIn("OnFailure=foundation-unit-failed@foundation-by-pnu-lane-cutover-g1.service", props)
        self.assertIn("SuccessExitStatus=75", props)
        self.assertEqual(args[-2:], [LANE, "1"])
        refused = [((LANE, "cutover", "1", "--auto"), {"SUDO_USER": "operator-a"}, 77),
                   (("lanes", "cutover", "1", "--auto"), {}, 64),
                   ((f"{LANE},parcel-zoning", "cutover", "1", "--auto"), {}, 64)]
        for args, env, code in refused:
            with self.subTest(args=args, env=env):
                self.log.unlink(missing_ok=True)
                result, calls = self.run_operator(*args, attended=False, flags=False, **env)
                self.assertEqual(result.returncode, code, result.stderr)
                self.assertFalse([call for call in calls if call["tool"] == "systemd-run"])
        # Only a first publish: a lane cut over already is not started again on its own.
        self.mark_cut_over(LANE)
        self.log.unlink(missing_ok=True)
        result, calls = self.run_operator(LANE, "cutover", "1", "--auto", attended=False, flags=False)
        self.assertEqual(result.returncode, 65, result.stderr)
        self.assertFalse([call for call in calls if call["tool"] == "systemd-run"])

    def test_the_run_claims_the_spark_pool_while_it_waits_and_leaves_no_claim_behind(self):
        # Root ADR-0435, the 2026-11-06 00:37Z replay: the cut-over waits for the running backfill with
        # its claim queued (the backfill yields to it, nothing lower starts), and takes it off at the end.
        holder = "foundation-lakehouse-maintenance.service"
        claims = self.root / "capacity"
        result, calls = self.runner(LANE, "1", FAKE_ACTIVATING=holder, FOUNDATION_CUTOVER_SPARK_WAIT_MINUTES="0")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertFalse([call for call in calls if call["tool"] == "systemd-run"])
        last = self.evidence()[-1]
        self.assertEqual(last["step"], "gold")
        self.assertIn("with the pool claimed", last["reason"])
        self.assertIn(holder, last["reason"])
        self.assertEqual(sorted(claims.iterdir()) if claims.exists() else [], [], "the claim is taken off at the end")

    def test_a_step_that_uses_no_spark_holds_no_claim(self):
        # Root ADR-0462, 2026-11-09 06:13Z..07:10Z: a run's claim held the spark pool through a latency
        # step and refused ten Silver loads at 07:00Z. The claim covers the gold and bake steps only.
        self.gates_ready()
        result, _ = self.runner(LANE, "1")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.evidence()[-1]["step"], "verify")
        self.assertTrue(self.probes())
        self.assertEqual([probe["claims"] for probe in self.probes()], [[]] * len(self.probes()))

    def test_a_step_starts_at_any_hour_even_inside_the_old_scheduled_window(self):
        # 2026-11-06 03:46:38Z: "would run into the scheduled window 04:30-21:50 UTC (budget 60 min)"
        # refused the parcel-ownership gold step. Every daily Spark start's minute, and that one, now
        # runs every step; the spark pool's claim, not the clock, keeps it apart from the batch.
        daily = sorted({(int(job["schedule"].split()[1]), int(job["schedule"].split()[0])) for job in JOBS
                        if job.get("pool") == "spark" and job["schedule"].split()[1].isdigit()})
        for hour, minute in [(3, 46), *daily]:
            with self.subTest(start=f"{hour:02d}:{minute:02d}"):
                result, calls = self.runner(LANE, "1", "--dry-run", now=at(hour, minute))
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertNotIn("would not start now", result.stderr)
        self.gates_ready()
        result, calls = self.runner(LANE, "1", now=at(3, 46))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.evidence()[-1]["step"], "verify")

    def test_a_lane_waiting_for_history_starts_nothing_until_the_history_is_loaded(self):
        # Root ADR-0479: a 실거래 window short of months shows wrong counts and medians, so a lane whose
        # line names first_publish_waits_for_history is not cut over while the check cannot say the
        # recent history is loaded (here no catalog answers it, exit 65 "cannot tell").
        lane = "parcel-real-transaction"
        self.assertTrue(CONTRACT["by_pnu_lanes"][lane]["first_publish_waits_for_history"])
        result, calls = self.runner(lane, "1")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertFalse([call for call in calls if call["tool"] in ("systemd-run", "curl")])
        (step,) = self.evidence()
        self.assertEqual((step["step"], step["outcome"]), ("history", "failed"))
        self.assertIn("cannot tell", step["reason"])

    def test_a_lane_whose_gold_inputs_are_not_loaded_waits_and_claims_nothing(self):
        # Root ADR-0471: 2026-11-09 parcel-building-permits (16:58Z) and parcel-nearby (17:42Z) claimed the
        # spark pool for a gold step whose planner refused in under 75 s, their Silver tables not loaded
        # yet, and parcel-nearby's 18:42Z claim held the pool for more than 18 minutes ahead of the load
        # that makes them. The check comes before the claim: a lane not ready waits (exit 75, no page).
        (self.probe / "WAITING").write_text("")
        result, calls = self.runner(LANE, "1")
        self.assertEqual(result.returncode, 75, result.stderr)
        self.assertFalse([call for call in calls if call["tool"] in ("systemd-run", "curl")])
        self.assertFalse((self.root / "capacity").exists() and any((self.root / "capacity").iterdir()),
                         "a lane not ready claims nothing")
        self.assertEqual([(step["step"], step["outcome"]) for step in self.evidence()],
                         [("history", "not-declared"), ("inputs", "waiting")])
        self.assertIn("silver.x", self.evidence()[-1]["reason"])
        self.assertEqual((self.probe / "inputs.log").read_text().split(), [by_pnu_kinds.lane_fields(LANE)["gold_table"]])

    def test_the_inputs_step_fails_when_the_catalog_cannot_tell(self):
        # The real check with no catalog settings: it cannot tell, so the run stops and pages, as history.
        del self.env["FOUNDATION_CUTOVER_INPUT_READINESS"]
        lane = "parcel-nearby"
        # A Gold the publisher builds is fed what the release's pipeline graph feeds it (root ADR-0564).
        shutil.copytree(PLATFORM / "docs/catalog", self.release / "docs/catalog", dirs_exist_ok=True)
        result, calls = self.runner(lane, "1")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertFalse([call for call in calls if call["tool"] in ("systemd-run", "curl")])
        self.assertEqual([(step["step"], step["outcome"]) for step in self.evidence()],
                         [("history", "not-declared"), ("inputs", "failed")])
        self.assertIn("cannot tell", self.evidence()[-1]["reason"])

    def test_the_operator_takes_lanes_listed_in_the_order_to_cut_them_over(self):
        # 2026-11-06: five lanes waited for their first publish, and contract order put the untimed
        # regulation-zones Gold second; the operator orders them so the light Gold builds go first.
        listed = f"{LANE},parcel-demolitions"
        result, calls = self.run_operator(listed, "cutover", "1")
        self.assertEqual(result.returncode, 0, result.stderr)
        args, _, _ = self.unit(calls)
        self.assertEqual(args[-2:], [listed, "1"])
        for args in ((f"{LANE},nope", "cutover", "1"), (f"{LANE},", "cutover", "1"), (f"{LANE},lanes", "cutover", "1"),
                     (listed, "bake", "1"), (f"{LANE};id,parcel-demolitions", "cutover", "1")):
            with self.subTest(args=args):
                self.log.unlink(missing_ok=True)
                result, calls = self.run_operator(*args)
                self.assertEqual(result.returncode, 64, result.stderr)
                self.assertEqual(calls, [])
        # The runner keeps the order given, leaves out a lane cut over already, and refuses a repeat.
        result, _ = self.run_operator(f"parcel-demolitions,{LANE}", "cutover", "1", "--dry-run", FOUNDATION_CUTOVER_NOW=NIGHT)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertLess(result.stderr.index("dry run parcel-demolitions gold:"), result.stderr.index(f"dry run {LANE} gold:"))
        self.mark_cut_over(LANE)
        result, _ = self.run_operator(f"parcel-demolitions,{LANE}", "cutover", "1", "--dry-run", FOUNDATION_CUTOVER_NOW=NIGHT)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn(f"dry run {LANE} gold:", result.stderr)
        result, _ = self.runner(f"{LANE},{LANE}", "1", "--dry-run")
        self.assertEqual(result.returncode, 65, result.stderr)

    def test_an_untimed_gold_is_shown_bounded_by_its_unit_limit(self):
        # A first full build never timed is bounded only by the unit it starts (the panel rebuild's
        # 160 minutes, which it reached ten times after 2026-10-20). A timed lane shows 60.
        lanes = untimed_lanes()
        if not lanes:
            self.skipTest("every lane's Gold job is timed")
        limit = next(job["time_limit_minutes"] for job in JOBS if job["id"] == "gold_panel_rebuild")
        shown = list(dict.fromkeys((LANE, lanes[0])))
        result, _ = self.runner(",".join(shown), "1", "--dry-run", now=at(2))
        self.assertEqual(result.returncode, 0, result.stderr)
        lines = result.stderr.splitlines()
        gold = {lane: next(line for line in lines if f"dry run {lane} gold:" in line) for lane in shown}
        self.assertIn(f"bounded by {limit} min", gold[lanes[0]])

    def test_a_gold_the_publisher_builds_is_its_own_job_s_unit(self):
        # Root ADR-0564, ADR-0567: parcel-nearby bakes gold.parcel_nearby_facility, which no Spark rebuild
        # builds. Its gold step starts the lane's own job unit, bounded by that job's limit, and it has no
        # parity with a bundle Gold. 2026-11-12..13: the Spark build of it held the rebuild lock four times
        # for 160 minutes and never committed.
        lane = "parcel-nearby"
        job = next(job for job in JOBS if job["systemd_service"] == f"foundation-gold-versions@{lane}.service")
        result, calls = self.runner(lane, "1", "--dry-run", now=at(2))
        self.assertEqual(result.returncode, 0, result.stderr)
        gold = next(line for line in result.stderr.splitlines() if f"dry run {lane} gold:" in line)
        self.assertIn(f"systemctl start foundation-gold-versions@{lane}.service", gold)
        self.assertIn(f"bounded by {job['time_limit_minutes']} min", gold)
        parity = next(line for line in result.stderr.splitlines() if f"dry run {lane} parity:" in line)
        self.assertIn("not-declared", parity)
        self.assertFalse([call for call in calls if call["tool"] in ("systemd-run", "systemctl")])

    def test_the_gold_step_of_a_publisher_built_gold_starts_its_unit_and_passes(self):
        lane = "parcel-nearby"
        result, calls = self.runner(lane, "1")
        started = [call["args"] for call in calls if call["tool"] == "systemctl" and call["args"][:1] == ["start"]]
        self.assertIn(["start", f"foundation-gold-versions@{lane}.service"], started, result.stderr)
        gold = [step for step in self.evidence() if step["step"] == "gold"]
        self.assertEqual(gold[-1]["outcome"], "passed", result.stderr)
        self.assertFalse([call for call in calls if call["tool"] == "systemd-run"
                          and any("gold-rebuild" in arg for arg in call["args"])])

    def test_a_dry_run_says_every_step_and_starts_nothing(self):
        result, calls = self.run_operator(LANE, "cutover", "1", "--dry-run", FOUNDATION_CUTOVER_NOW=NIGHT)
        self.assertEqual(result.returncode, 0, result.stderr)
        for step in ("history", "inputs", "preview", "gold", "parity", "bake", "equality", "latency", "publish",
                     "monitor-sample", "verify"):
            self.assertIn(f"dry run {LANE} {step}:", result.stderr)
        self.assertFalse([call for call in calls if call["tool"] in ("systemd-run", "systemctl")])
        self.assertFalse((self.bake / "cutover").exists())
        self.assertFalse((self.etc / f"{by_pnu_kinds.lane_fields(LANE)['monitor_group']}.env").exists())
        # A preview that does not answer is a step that could not start.
        result, _ = self.run_operator(LANE, "cutover", "1", "--dry-run", FOUNDATION_CUTOVER_NOW=NIGHT,
                                      FAKE_CURL_CODE="521")
        self.assertEqual(result.returncode, 1, result.stderr)
        # `lanes` is every lane of the contract, a cut-over one left out.
        result, _ = self.run_operator("lanes", "cutover", "1", "--dry-run", FOUNDATION_CUTOVER_NOW=NIGHT)
        self.assertEqual(result.returncode, 0, result.stderr)
        for lane in host_cut_lanes():
            self.assertIn(f"dry run {lane} gold:", result.stderr)
        self.assertNotIn("dry run parcel-zoning gold:", result.stderr)
        self.mark_cut_over(LANE)
        result, _ = self.run_operator("lanes", "cutover", "1", "--dry-run", FOUNDATION_CUTOVER_NOW=NIGHT)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn(f"dry run {LANE} gold:", result.stderr)
        # The kinds share one monitor file: one kind's line there leaves the others to cut over.
        kinds = [lane for lane in by_pnu_kinds.kinds() if lane in host_cut_lanes() and lane != LANE]
        self.mark_cut_over(kinds[0])
        result, _ = self.run_operator("lanes", "cutover", "1", "--dry-run", FOUNDATION_CUTOVER_NOW=NIGHT)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn(f"dry run {kinds[0]} gold:", result.stderr)
        self.assertIn(f"dry run {kinds[1]} gold:", result.stderr)


if __name__ == "__main__":
    unittest.main()
