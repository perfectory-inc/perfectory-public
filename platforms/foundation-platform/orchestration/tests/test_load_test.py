"""The load tests' declaration (config/load-test.contract.json, orchestration/load/read-paths.js): the
scenarios, the SLOs and the budget are declared once, and the plan fits the owner's cap.

- every scenario's planned requests (its journeys times its flow's bound, plus each instance's setup) fit its
  budget_requests, their sum fits cost.request_budget, and that budget's worst case (no free tier left) plus the tasks
  fits cost.cap_usd;
- the journey's bound is the flow's own count, and every lane, gateway and door it names is the contracts';
- the script holds no number of an SLO or a shape: it reads them from the contract;
- k6 is the version contract's image, copied into the code location image the load task runs.
"""

import itertools
import json
import math
import pathlib
import re
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
ROOT = PLATFORM.parents[1]
LOAD = json.loads((PLATFORM / "config" / "load-test.contract.json").read_text(encoding="utf-8"))
CONNECTIONS = json.loads((PLATFORM / "config" / "r2-connections.contract.json").read_text(encoding="utf-8"))
PLATFORM_CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
SCRIPT = (PLATFORM / "orchestration" / "load" / "read-paths.js").read_text(encoding="utf-8")
SCRIPTS = {name: (PLATFORM / "orchestration" / "load" / name).read_text(encoding="utf-8") for name in ("read-paths.js", "services.js", "stages.js")}
UNITS = {"s": 1, "m": 60, "h": 3600}


def seconds(text):
    number, unit = re.fullmatch(r"(\d+)([smh])", text).groups()
    return int(number) * UNITS[unit]


def planned_iterations(scenario):
    """The iterations a scenario starts: an arrival rate over its time (k6 ramps linearly within a stage), or the most a
    screen's opens anew, at once and each time its stream ends; and those of the scenario beside it."""
    if scenario["executor"] == "ramping-vus":
        screens, total = scenario["startVUs"], float(scenario["startVUs"])
        lasts = LOAD["flows"][scenario["flow"]]["stream_seconds"]
        for stage in scenario["stages"]:
            total += max(0, stage["target"] - screens) + max(screens, stage["target"]) * seconds(stage["duration"]) / lasts
            screens = stage["target"]
        return total + (planned_iterations(scenario["beside"]) if "beside" in scenario else 0)
    unit = seconds(scenario["timeUnit"])
    if scenario["executor"] == "constant-arrival-rate":
        return scenario["rate"] * seconds(scenario["duration"]) / unit
    assert scenario["executor"] == "ramping-arrival-rate", scenario["executor"]
    rate, total = scenario["startRate"], 0.0
    for stage in scenario["stages"]:
        total += (rate + stage["target"]) / 2 * seconds(stage["duration"]) / unit
        rate = stage["target"]
    return total


def setup_requests(flow):
    """A setup's reads: round 1's seed probes and manifest, or a round 2 flow's own count."""
    return LOAD["flows"][flow].get("setup_requests", LOAD["sampling"]["max_probes"] + 1)


def planned_requests(scenario):
    setup = scenario["instances"] * setup_requests(scenario["flow"])
    return planned_iterations(scenario) * LOAD["flows"][scenario["flow"]]["mean_requests_per_iteration"] + setup


def cost_of(round_number):
    return LOAD["cost"] if round_number == 1 else LOAD[f"cost_round_{round_number}"]


class ThePlanFitsTheCap(unittest.TestCase):
    def test_every_scenario_fits_its_budget_and_all_fit_the_request_budget(self):
        for name, scenario in LOAD["scenarios"].items():
            self.assertLessEqual(planned_requests(scenario), scenario["budget_requests"], name)
            self.assertIn(scenario["flow"], LOAD["flows"], name)
            self.assertGreaterEqual(scenario["instances"], 1, name)
        # Each round's scenarios within that round's request budget (round 1 the cost block, the others cost_round_N).
        rounds = {scenario.get("round", 1) for scenario in LOAD["scenarios"].values()}
        self.assertEqual(rounds, {1, 2, 3, 4})
        for round_number in rounds:
            budgets = sum(scenario["budget_requests"] for scenario in LOAD["scenarios"].values() if scenario.get("round", 1) == round_number)
            self.assertLessEqual(budgets, cost_of(round_number)["request_budget"], round_number)

    def test_the_worst_case_with_no_free_tier_fits_the_cap(self):
        for round_number in (1, 2, 3, 4):
            cost = cost_of(round_number)
            worst = cost["request_budget"] / 1_000_000 * cost["worst_case_usd_per_million_requests"] + cost["aws_usd_estimate"]
            self.assertLessEqual(worst, cost["cap_usd"], round_number)

    def test_each_instance_s_share_leaves_it_iterations(self):
        # The script's per-instance ceiling: (budget / instances - setup) / mean looks, which must cover its plan.
        for name, scenario in LOAD["scenarios"].items():
            bound = LOAD["flows"][scenario["flow"]]["mean_requests_per_iteration"]
            ceiling = (scenario["budget_requests"] / scenario["instances"] - setup_requests(scenario["flow"])) // bound
            self.assertGreaterEqual(ceiling * scenario["instances"], planned_iterations(scenario) - scenario["instances"], name)


class TheFlowsNameWhatIsServed(unittest.TestCase):
    def test_the_journey_s_bound_is_its_own_count(self):
        journey = LOAD["flows"]["journey"]
        side = 2 * journey["viewport_radius"] + 1
        base = len(journey["units"]) * (side * side + side + side * side) + 1 + len(journey["parcel_lanes"]) + journey["building"]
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

    def test_the_spread_flow_s_bound_is_its_own_count_and_its_lanes_are_the_parcel_gateway_s(self):
        # A look is one tile and, for each PNU, the panel path and every lane read once.
        spread = LOAD["flows"]["spread"]
        self.assertEqual(1 + spread["pnus_per_tile"] * (1 + len(spread["spread_lanes"])), spread["max_requests_per_iteration"])
        self.assertEqual(spread["max_requests_per_iteration"], spread["mean_requests_per_iteration"])
        served = sorted(lane for lane, entry in CONNECTIONS["by_pnu_lanes"].items() if entry.get("host") == "parcel_by_pnu_gateway")
        self.assertEqual(sorted(spread["spread_lanes"]), served)

    def test_every_lane_gateway_and_door_is_the_contracts(self):
        for lane in LOAD["flows"]["journey"]["parcel_lanes"]:
            self.assertEqual(CONNECTIONS["by_pnu_lanes"][lane]["host"], "parcel_by_pnu_gateway", lane)
        self.assertIn("connections.vector_tile_gateway.runtime_manifest.path", SCRIPT)
        self.assertIn(LOAD["sampling"]["seed_unit"], LOAD["flows"]["journey"]["units"])
        for name in ("vector_tile_gateway", "parcel_by_pnu_gateway", "building_by_pnu_gateway"):
            self.assertIn(f"connections.{name}", SCRIPT, name)

    def test_the_login_flow_is_one_token_grant_through_the_nat_with_the_load_clients(self):
        login = LOAD["flows"]["identity_login"]
        self.assertEqual((login["max_requests_per_iteration"], login["mean_requests_per_iteration"], login["setup_requests"]), (1, 1, 0))
        self.assertEqual((login["script"], LOAD["slo"]["kinds"][login["kind"]]["script"]), ("services.js", "services.js"))
        self.assertEqual(LOAD["scenarios"]["identity_steps"]["egress"], "nat")
        self.assertIn("identity.token_url", SCRIPTS["services.js"])
        self.assertIn("grant_type=client_credentials", SCRIPTS["services.js"])
        self.assertIn('"egress"]) delete shape[own]', SCRIPTS["services.js"])
        self.assertIn("load_clients", PLATFORM_CONTRACT["identity"]["secrets"])

    def test_round_two_s_flows_count_their_own_bounds_and_ask_the_contracts_services(self):
        listing, data, catalog = (LOAD["flows"][name] for name in ("listing_read", "data_read", "catalog_read"))
        self.assertEqual(2 + listing["details_per_list"], listing["max_requests_per_iteration"])
        self.assertEqual(4, data["max_requests_per_iteration"])
        self.assertEqual(catalog["tables_per_look"], catalog["max_requests_per_iteration"])
        self.assertEqual((listing["setup_requests"], data["setup_requests"], catalog["setup_requests"]),
                         (0, 1 + data["setup_parents"], 2 + catalog["setup_namespaces"]))
        for flow in (listing, data, catalog):
            self.assertEqual(flow["script"], "services.js")
            self.assertEqual(flow["max_requests_per_iteration"], flow["mean_requests_per_iteration"])
            self.assertEqual(LOAD["slo"]["kinds"][flow["kind"]]["script"], "services.js")
        # The listing and data APIs are the API edge's (its token skips the edge's count: checks.load.load_tokens).
        for flow in (listing, data):
            self.assertIn(flow["service"], PLATFORM_CONTRACT["api_edge"]["apis"])
        self.assertIn("api_edge", PLATFORM_CONTRACT["checks"]["load"]["load_tokens"])
        self.assertIn("platform.api_edge.hostname", SCRIPTS["services.js"])
        # Each round 2 scenario's steps are shorter than target tracking's scale-out: three one-minute points over target.
        for scenario in LOAD["scenarios"].values():
            if scenario.get("round", 1) in (2, 3):
                self.assertTrue(all(seconds(stage["duration"]) <= 60 for stage in scenario.get("stages", [])))

    def test_round_three_reads_the_sign_in_s_app_and_the_member_api_through_the_edge_and_watches_what_exists(self):
        login, member = LOAD["flows"]["login_page"], LOAD["flows"]["member_read"]
        owner, key = login["app_from"].split(".")
        self.assertTrue(PLATFORM_CONTRACT[owner][key].endswith("_client_id"))
        self.assertIn("SIGN_IN_APP", SCRIPTS["services.js"])
        self.assertEqual(LOAD["scenarios"]["login_page_steps"]["egress"], "nat")
        self.assertIn(member["service"], PLATFORM_CONTRACT["api_edge"]["apis"])
        for name in LOAD["watch"]["services"]:
            # One whose folder says what it is has the folder's name (prod_check.py watch).
            folder = (PLATFORM.parents[1] / "products/gongzzang/apps/web" if name == "gongzzang_app"
                      else PLATFORM / "services" / f"foundation-{name.replace('_', '-')}") / "service.json"
            if "service" in PLATFORM_CONTRACT[name] or not folder.is_file():
                self.assertTrue(PLATFORM_CONTRACT[name]["service"]["name"].startswith(PLATFORM_CONTRACT["tags"]["project"]), name)
        self.assertTrue(PLATFORM_CONTRACT["database"]["identifier"])

    def test_the_signed_in_gongzzang_flow_signs_in_each_load_member_and_answers_the_required_terms(self):
        gongzzang = LOAD["flows"]["gongzzang_member"]
        members = gongzzang["members"]
        # The start, the authorize, the form, the callback, the standing and the list, and one consent for each required kind.
        self.assertEqual(gongzzang["setup_sign_in_requests"], 6 + len(gongzzang["required_terms"]))
        # The first member signs in twice, with a sign-out between.
        self.assertEqual(gongzzang["setup_requests"],
                         1 + gongzzang["setup_sign_in_requests"] * (members + 1) + gongzzang["setup_sign_out_requests"]
                         + gongzzang["setup_listing_requests"] + gongzzang["setup_talk_requests"])
        # The refusal the run looks for is the listing service's own word for it.
        listing_api = (PLATFORM / "services" / "foundation-listing-api" / "src" / "refusal.rs").read_text(encoding="utf-8")
        self.assertIn(f'"{gongzzang["new_listing_refusal"]}"', listing_api)
        member = json.loads((PLATFORM / "generated" / "openapi" / "member.v1.json").read_text(encoding="utf-8"))
        kinds = member["components"]["schemas"]["ConsentTerms"]["properties"]["kind"]["enum"]
        self.assertTrue(set(gongzzang["required_terms"]) < set(kinds))
        self.assertIn("GONGZZANG_LOAD", SCRIPTS["services.js"])
        self.assertIn(gongzzang["service"], LOAD["watch"]["services"])

    def test_a_deploy_s_last_look_asks_both_services_as_a_member_who_has_not_verified_who_they_are(self):
        flow = LOAD["flows"][LOAD["scenarios"]["gongzzang_smoke"]["flow"]]
        self.assertTrue(PLATFORM_CONTRACT["identity"]["synthetic_members"][flow["members_of"]])
        # The start, the authorize, the form, the callback and the standing twice, the doors, and a sign-out.
        self.assertEqual(flow["setup_requests"], 2 * 5 + len(flow["doors"]) + LOAD["flows"]["gongzzang_member"]["setup_sign_out_requests"])
        said = []
        for name in ("member", "listing"):
            paths = json.loads((PLATFORM / "generated" / "openapi" / f"{name}.v1.json").read_text(encoding="utf-8"))["paths"]
            asked = [door for door in flow["doors"] for path, ways in paths.items()
                     if "get" in ways and re.fullmatch(re.sub(r"\{\w+\}", "[^/]+", path), door.removeprefix("/api/platform"))]
            self.assertEqual(len(asked), 1, name)
            said += asked
        self.assertEqual(sorted(said), sorted(flow["doors"]))
        door = (PLATFORM / "crates" / "technical" / "service-shell" / "src" / "access.rs").read_text(encoding="utf-8")
        self.assertIn(f'"{flow["refusal"]}"', door)

    def test_the_screens_flow_holds_no_more_streams_a_member_than_the_service_opens_for_one_and_stands_under_the_site_s_limits(self):
        flow, signed_in = LOAD["flows"]["gongzzang_stream"], LOAD["flows"]["gongzzang_member"]
        made = PLATFORM_CONTRACT["identity"]["synthetic_members"]["load"]["count"]
        self.assertLessEqual(max(flow["members"], signed_in["members"]), made)
        # The terms, each member's sign-in and the first look at the stream.
        self.assertEqual(flow["setup_requests"], 1 + signed_in["setup_sign_in_requests"] * flow["members"] + 1)
        # The stream and the four reads of a screen that hears for the first time.
        self.assertEqual((flow["max_requests_per_iteration"], len(flow["member_reads"])), (5, 3))
        news = (PLATFORM.parents[1] / "packages" / "ui" / "news.ts").read_text(encoding="utf-8")
        self.assertIn(f"BACK_WITHIN_MS = {flow['back_within_seconds']}_000;", news)
        self.assertIn(f"NEXT_AFTER_MS = {flow['next_after_seconds']}_000;", news)
        live = (PLATFORM / "services" / "foundation-member-api" / "src" / "live.rs").read_text(encoding="utf-8")
        by_one = int(re.search(r"OPEN_BY_ONE: usize = (\d+);", live)[1])
        self.assertIn(f"LASTS: Duration = Duration::from_secs({flow['stream_seconds']});", live)
        self.assertLess(flow["whole_seconds"], flow["stream_seconds"])
        self.assertLess(flow["stream_seconds"], seconds(flow["stream_timeout"]))
        for name, scenario in LOAD["scenarios"].items():
            if scenario["flow"] == "gongzzang_stream":
                # A virtual user's member is its number's: the ones beside may take any numbers among the screens'.
                users = max(stage["target"] for stage in scenario["stages"]) + scenario.get("beside", {}).get("maxVUs", 0)
                self.assertLessEqual(math.ceil(users / flow["members"]), by_one, name)
                if "cut_at" in scenario:
                    # Cut off as a stage begins, which every screen is back within, and heard to its next stream's end.
                    ends = list(itertools.accumulate(seconds(stage["duration"]) for stage in scenario["stages"]))
                    self.assertIn(scenario["cut_at"], ends[:-2], name)
                    self.assertGreaterEqual(ends[-1] - scenario["cut_at"], flow["back_within_seconds"] + flow["stream_seconds"], name)
                if "beside" in scenario:
                    self.assertEqual(seconds(scenario["beside"]["duration"]), sum(seconds(stage["duration"]) for stage in scenario["stages"]), name)
        self.assertIn('if (siteToken && scenario.flow !== "gongzzang_stream")', SCRIPTS["services.js"])

    def test_the_slo_names_each_kind_the_flows_ask(self):
        self.assertEqual({kind for kind, slo in LOAD["slo"]["kinds"].items() if "script" not in slo}, {"tile", "panel"})
        self.assertEqual({flow["kind"] for flow in LOAD["flows"].values() if "kind" in flow},
                         {kind for kind, slo in LOAD["slo"]["kinds"].items() if slo.get("script") == "services.js"})
        for kind, slo in LOAD["slo"]["kinds"].items():
            self.assertLess(slo["p95_ms"], slo["p99_ms"], kind)
        self.assertLess(LOAD["slo"]["error_rate"], LOAD["slo"]["abort_error_rate"])


class TheScriptHoldsNoNumbers(unittest.TestCase):
    def test_no_threshold_or_shape_is_written_in_the_scripts(self):
        # A threshold expression with a literal (p(95)<300, rate<0.01) or a shape key with a value is the contract's.
        for script, text in SCRIPTS.items():
            self.assertNotRegex(text, r"p\(\d+\)\s*<\s*\d", script)
            self.assertNotRegex(text, r"rate\s*<\s*0?\.\d", script)
            self.assertNotRegex(text, r"\b(rate|duration|stages|preAllocatedVUs|maxVUs|target)\s*:\s*[\d\"\[]", script)
            self.assertNotRegex(text, r"\b\d{19}\b", "a PNU is drawn at run time, never written")
            for flow in LOAD["flows"].values():
                for name in flow["steps"].values():
                    self.assertNotIn(json.dumps(name), text, "a step's group name is the contract's")
            for host in ("perfectory.io", "https://tiles", "https://catalog", "https://api"):
                self.assertNotIn(host, text, (script, host))


class K6IsThePinnedImage(unittest.TestCase):
    def test_the_code_location_image_copies_the_version_contract_s_k6(self):
        pins = json.loads((ROOT / "tools" / "technology-versions.contract.json").read_text(encoding="utf-8"))["container_images"]
        [k6] = [image for image in pins if image.startswith("grafana/k6:")]
        dockerfile = (PLATFORM / "orchestration" / "deploy" / "Dockerfile.aws").read_text(encoding="utf-8")
        self.assertIn(f"COPY --from={k6}@{pins[k6]} /usr/bin/k6 /usr/local/bin/k6", dockerfile)


if __name__ == "__main__":
    unittest.main()
