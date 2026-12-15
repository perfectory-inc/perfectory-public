"""The load tests' declaration (root ADR-0649; config/load-test.contract.json, orchestration/load/read-paths.js): the
scenarios, the SLOs and the budget are declared once, and the plan fits the owner's cap.

- every scenario's planned requests (its journeys times its flow's bound, plus each instance's setup) fit its
  budget_requests, their sum fits cost.request_budget, and that budget's worst case (no free tier left) plus the tasks
  fits cost.cap_usd;
- the journey's bound is the flow's own count, and every lane, gateway and door it names is the contracts';
- the script holds no number of an SLO or a shape: it reads them from the contract;
- k6 is the version contract's image, copied into the code location image the load task runs.
"""

import json
import math
import pathlib
import re
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
ROOT = PLATFORM.parents[1]
LOAD = json.loads((PLATFORM / "config" / "load-test.contract.json").read_text(encoding="utf-8"))
CONNECTIONS = json.loads((PLATFORM / "config" / "r2-connections.contract.json").read_text(encoding="utf-8"))
DOORS = json.loads((PLATFORM / "config" / "cdn-front-door.contract.json").read_text(encoding="utf-8"))
SCRIPT = (PLATFORM / "orchestration" / "load" / "read-paths.js").read_text(encoding="utf-8")
UNITS = {"s": 1, "m": 60, "h": 3600}


def seconds(text):
    number, unit = re.fullmatch(r"(\d+)([smh])", text).groups()
    return int(number) * UNITS[unit]


def planned_iterations(scenario):
    """The iterations an arrival-rate scenario starts: its rate over its time (k6 ramps linearly within a stage)."""
    unit = seconds(scenario["timeUnit"])
    if scenario["executor"] == "constant-arrival-rate":
        return scenario["rate"] * seconds(scenario["duration"]) / unit
    assert scenario["executor"] == "ramping-arrival-rate", scenario["executor"]
    rate, total = scenario["startRate"], 0.0
    for stage in scenario["stages"]:
        total += (rate + stage["target"]) / 2 * seconds(stage["duration"]) / unit
        rate = stage["target"]
    return total


def planned_requests(scenario):
    setup = scenario["instances"] * (LOAD["sampling"]["max_probes"] + 1)
    return planned_iterations(scenario) * LOAD["flows"][scenario["flow"]]["mean_requests_per_iteration"] + setup


class ThePlanFitsTheCap(unittest.TestCase):
    def test_every_scenario_fits_its_budget_and_all_fit_the_request_budget(self):
        for name, scenario in LOAD["scenarios"].items():
            self.assertLessEqual(planned_requests(scenario), scenario["budget_requests"], name)
            self.assertIn(scenario["flow"], LOAD["flows"], name)
            self.assertGreaterEqual(scenario["instances"], 1, name)
        self.assertLessEqual(sum(scenario["budget_requests"] for scenario in LOAD["scenarios"].values()), LOAD["cost"]["request_budget"])

    def test_the_worst_case_with_no_free_tier_fits_the_cap(self):
        cost = LOAD["cost"]
        worst = cost["request_budget"] / 1_000_000 * cost["worst_case_usd_per_million_requests"] + cost["aws_usd_estimate"]
        self.assertLessEqual(worst, cost["cap_usd"])

    def test_each_instance_s_share_leaves_it_iterations(self):
        # The script's per-instance ceiling: (budget / instances - setup) / mean looks, which must cover its plan.
        for name, scenario in LOAD["scenarios"].items():
            bound = LOAD["flows"][scenario["flow"]]["mean_requests_per_iteration"]
            ceiling = (scenario["budget_requests"] / scenario["instances"] - LOAD["sampling"]["max_probes"] - 1) // bound
            self.assertGreaterEqual(ceiling * scenario["instances"], planned_iterations(scenario) - scenario["instances"], name)


class TheFlowsNameWhatIsServed(unittest.TestCase):
    def test_the_journey_s_bound_is_its_own_count(self):
        journey = LOAD["flows"]["journey"]
        side = 2 * journey["viewport_radius"] + 1
        base = len(journey["units"]) * (side * side + side + side * side) + 1 + len(journey["parcel_lanes"]) + journey["building"] + 1
        explore = journey["explore"]
        extra = len(journey["units"]) * (journey["zoom_out_levels"] * side * side + explore["zoom_out"] * side * side
                                         + explore["pan"] * side + explore["zoom_in"] * side * side)
        self.assertEqual(base + extra, journey["max_requests_per_iteration"])
        self.assertEqual(math.ceil(base + journey["mix"]["explore_share"] * extra), journey["mean_requests_per_iteration"])
        self.assertTrue(0 < journey["mix"]["explore_share"] < 1)
        cold = LOAD["flows"]["cold"]
        pair = cold["cache_pair"]
        pair_side = 2 * pair["viewport_radius"] + 1
        self.assertEqual(1 + cold["pnus_per_tile"] + 2 * pair["repeats"] * pair_side * pair_side, cold["max_requests_per_iteration"])
        self.assertAlmostEqual(1 + cold["pnus_per_tile"] + pair["share"] * 2 * pair["repeats"] * pair_side * pair_side,
                               cold["mean_requests_per_iteration"], delta=0.1)

    def test_the_shadow_flow_s_bound_is_its_own_count_and_its_lane_projects_one_sido(self):
        # Root ADR-0651: a look is one tile and, for each PNU, both paths read twice.
        shadow = LOAD["flows"]["shadow"]
        self.assertEqual(1 + 4 * shadow["pnus_per_tile"], shadow["max_requests_per_iteration"])
        self.assertEqual(shadow["max_requests_per_iteration"], shadow["mean_requests_per_iteration"])
        self.assertEqual(CONNECTIONS["by_pnu_lanes"][shadow["shadow_lane"]]["host"], "parcel_by_pnu_gateway")
        platform = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
        projecting = [lane["environment"] for lane in platform["collect"]["lanes"].values()
                      if lane.get("environment", {}).get("LANE") == shadow["shadow_lane"]]
        self.assertEqual(len(projecting), 1)
        self.assertRegex(projecting[0]["SHADOW_SIDO"], r"^[0-9]{2}$")
        self.assertEqual(projecting[0]["SHADOW_TABLE"], f"{platform['tags']['project']}-{platform['by_pnu_shadow']['table']}")
        west, south, east, north = shadow["bbox"]
        self.assertTrue(west < east and south < north)
        for name, scenario in LOAD["scenarios"].items():
            self.assertEqual(scenario["flow"] == "shadow", name.startswith("shadow_"), name)

    def test_the_spread_flow_s_bound_is_its_own_count_and_its_lanes_are_the_parcel_gateway_s(self):
        # Root ADR-0651: a look is one tile and, for each PNU, the panel path and every lane read once.
        spread = LOAD["flows"]["spread"]
        self.assertEqual(1 + spread["pnus_per_tile"] * (1 + len(spread["spread_lanes"])), spread["max_requests_per_iteration"])
        self.assertEqual(spread["max_requests_per_iteration"], spread["mean_requests_per_iteration"])
        served = sorted(lane for lane, entry in CONNECTIONS["by_pnu_lanes"].items() if entry.get("host") == "parcel_by_pnu_gateway")
        self.assertEqual(sorted(spread["spread_lanes"]), served)

    def test_every_lane_gateway_and_door_is_the_contracts(self):
        for lane in LOAD["flows"]["journey"]["parcel_lanes"]:
            self.assertEqual(CONNECTIONS["by_pnu_lanes"][lane]["host"], "parcel_by_pnu_gateway", lane)
        self.assertIn(LOAD["tile_manifest"]["door"], DOORS["doors"])
        self.assertIn("public_hostname", DOORS["doors"][LOAD["tile_manifest"]["door"]])
        self.assertIn(LOAD["sampling"]["seed_unit"], LOAD["flows"]["journey"]["units"])
        for name in ("vector_tile_gateway", "parcel_by_pnu_gateway", "building_by_pnu_gateway"):
            self.assertIn(f"connections.{name}", SCRIPT, name)

    def test_the_slo_names_each_kind_the_flows_ask(self):
        self.assertEqual(set(LOAD["slo"]["kinds"]), {"tile", "panel", "page"})
        for kind, slo in LOAD["slo"]["kinds"].items():
            self.assertLess(slo["p95_ms"], slo["p99_ms"], kind)
        self.assertLess(LOAD["slo"]["error_rate"], LOAD["slo"]["abort_error_rate"])


class TheScriptHoldsNoNumbers(unittest.TestCase):
    def test_no_threshold_or_shape_is_written_in_the_script(self):
        # A threshold expression with a literal (p(95)<300, rate<0.01) or a shape key with a value is the contract's.
        self.assertNotRegex(SCRIPT, r"p\(\d+\)\s*<\s*\d")
        self.assertNotRegex(SCRIPT, r"rate\s*<\s*0?\.\d")
        self.assertNotRegex(SCRIPT, r"\b(rate|duration|stages|preAllocatedVUs|maxVUs|target)\s*:\s*[\d\"\[]")
        self.assertNotRegex(SCRIPT, r"\b\d{19}\b", "a PNU is drawn at run time, never written")
        for flow in LOAD["flows"].values():
            for name in flow["steps"].values():
                self.assertNotIn(json.dumps(name), SCRIPT, "a step's group name is the contract's")
        for host in ("perfectory.io", "https://tiles", "https://catalog"):
            self.assertNotIn(host, SCRIPT.split("export const options")[1], host)


class K6IsThePinnedImage(unittest.TestCase):
    def test_the_code_location_image_copies_the_version_contract_s_k6(self):
        pins = json.loads((ROOT / "tools" / "technology-versions.contract.json").read_text(encoding="utf-8"))["container_images"]
        [k6] = [image for image in pins if image.startswith("grafana/k6:")]
        dockerfile = (PLATFORM / "orchestration" / "dagster" / "Dockerfile.aws").read_text(encoding="utf-8")
        self.assertIn(f"COPY --from={k6}@{pins[k6]} /usr/bin/k6 /usr/local/bin/k6", dockerfile)
        self.assertTrue((ROOT / LOAD["decision"]).is_file())


if __name__ == "__main__":
    unittest.main()
