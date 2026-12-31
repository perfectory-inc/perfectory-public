"""The check runner's load-test (aws/prod_check.py load-test, config/load-test.contract.json), apart from the other checks'
tests (test_aws_prod_check.py, whose fakes and runner it uses): it runs one execution segment of a declared scenario with
k6 from the shared start, gives k6 each flow's own values alone (the Workers' load tokens, the catalog reader's token, the
login's load clients, the sign-in's member app, the signed-in Gongzzang flow's members and Access token), and its first
instance prints the database's and the services' CloudWatch minutes over the run; a failed upload or metrics read keeps
the run's rows.
"""

import json
import unittest

from test_aws_prod_check import Answer, CLIENT, CONTRACT, ENV, S3, Secrets, Ssm, prod_check, run


class SignInParameter:
    def __init__(self, apps):
        self.apps, self.asked = apps, []

    def get_parameter(self, Name):  # noqa: N803 - boto3's parameter name
        self.asked.append(Name)
        return {"Parameter": {"Value": json.dumps(self.apps)}}


class WatchedMetrics:
    """GetMetricData answering one point a query, or refusing."""

    def __init__(self, failing=False, value=1.0, at="2026-12-28T00:00:00Z"):
        self.failing, self.asked, self.value, self.at = failing, [], value, at

    def get_metric_data(self, MetricDataQueries, **_):  # noqa: N803 - boto3's parameter name
        if self.failing:
            raise OSError("throttled")
        self.asked += MetricDataQueries
        return {"MetricDataResults": [{"Label": query["Label"], "Timestamps": [self.at][:self.value is not None],
                                       "Values": [self.value][:self.value is not None]}
                                      for query in MetricDataQueries]}


class LoadTestRunsOneSegmentWithK6(unittest.TestCase):
    LOAD = json.loads(prod_check.LOAD_CONTRACT.read_text(encoding="utf-8"))

    def k6(self, code=0, held=True, write=True):
        ran = []

        def fake(command, env=None, stop=None):
            ran.append(command)
            self.k6_env, self.k6_stop = env, stop
            path = next(arg.split("=", 1)[1] for arg in command if arg.startswith("SUMMARY_PATH="))
            if write:
                with open(path, "w", encoding="utf-8") as summary:
                    json.dump({"scenario": "ramp", "slo_held": held, "state": {"testRunDurationMs": 5.0}, "metrics": {
                        "http_reqs": {"type": "counter", "values": {"count": 10}, "thresholds": None}}}, summary)
            return code, "line 1\nline 2\n", 0.42

        return fake, ran

    def test_it_runs_its_segment_from_the_shared_start_and_prints_the_summary(self):
        fake, ran = self.k6()
        slept = []
        instances = self.LOAD["scenarios"]["ramp"]["instances"]
        args = {"scenario": "ramp", "instance": 1, "instances": instances, "start_at": 1_000_060_000}
        code, lines = run(["load-test", json.dumps(args)], k6=fake, slept=slept)
        self.assertEqual(code, 0, lines)
        self.assertEqual(slept, [60.0])
        [command] = ran
        self.assertEqual(command[:2], ["k6", "run"])
        self.assertEqual(command[command.index("--execution-segment") + 1], f"1/{instances}:2/{instances}")
        self.assertEqual(command[command.index("--execution-segment-sequence") + 1],
                         ",".join(["0"] + [f"{at}/{instances}" for at in range(1, instances)] + ["1"]))
        self.assertIn("SCENARIO=ramp", command)
        # Every sample streams to the task's disk while it runs, beside the summary.
        self.assertRegex(command[command.index("--out") + 1], r"^csv=.+ramp-1\.csv\.gz$")
        self.assertEqual(command[-1], str(prod_check.LOAD_SCRIPT))
        self.assertTrue(prod_check.LOAD_SCRIPT.is_file())
        self.assertEqual(lines[0], {"instance": 1, "metric": "http_reqs", "type": "counter", "values": {"count": 10}, "thresholds": None})
        self.assertEqual({key: lines[1][key] for key in ("scenario", "k6_exit", "slo_held", "cpu_busiest", "k6_log")},
                         {"scenario": "ramp", "k6_exit": 0, "slo_held": True, "cpu_busiest": 0.42, "k6_log": ["line 1", "line 2"]})
        self.assertEqual(lines[-1], {"check": "load-test", "ok": True, "rows": 2})
        # k6's web dashboard serves this task alone and exports its report beside the summary.
        self.assertEqual((self.k6_env["K6_WEB_DASHBOARD"], self.k6_env["K6_WEB_DASHBOARD_HOST"]), ("true", "127.0.0.1"))
        self.assertTrue(self.k6_env["K6_WEB_DASHBOARD_EXPORT"].endswith("dashboard.html"))
        # With no run name (no launcher) nothing is uploaded.
        self.assertEqual((lines[1]["uploaded"], lines[1]["upload_error"]), ([], None))
        self.assertNotIn("browser", lines[1])

    def test_its_files_go_under_the_run_s_prefix_and_a_failed_upload_keeps_the_rows(self):
        results = CONTRACT["checks"]["load"]["results"]
        for failing in (False, True):
            s3 = S3(failing)
            fake, _ = self.k6()
            args = {"scenario": "smoke", "run": "prod-check-123"}
            code, lines = run(["load-test", json.dumps(args)], k6=fake, clients={"s3": s3})
            self.assertEqual(code, 0, lines)
            verdict = lines[-2]
            if failing:
                self.assertEqual((verdict["uploaded"], verdict["upload_error"]), ([], "OSError: refused"))
                continue
            self.assertEqual(verdict["uploaded"], [f"{results['prefix']}prod-check-123/0/summary.json"])
            self.assertEqual(s3.put, [(results["bucket"], f"{results['prefix']}prod-check-123/0/summary.json")])

    def test_each_worker_s_load_token_goes_to_k6_s_environment_and_never_into_a_row(self):
        # W139b: checks.load.load_tokens; a slot with no value yet sends nothing and the verdict names who got one.
        tokens = CONTRACT["checks"]["load"]["load_tokens"]
        slot = lambda name: f"{CONTRACT['tags']['project']}/source/{CONTRACT['collect']['source_secrets'][name]}"  # noqa: E731
        [first, *rest] = sorted(tokens)
        secrets = Secrets({slot(tokens[first]): "synthetic-token-1"})
        fake, _ = self.k6()
        code, lines = run(["load-test", '{"scenario": "smoke"}'], k6=fake, clients={"secretsmanager": secrets})
        self.assertEqual(code, 0, lines)
        self.assertEqual(sorted(secrets.asked), sorted(slot(name) for name in tokens.values()))
        self.assertEqual(json.loads(self.k6_env["LOAD_TOKENS"]), {first: "synthetic-token-1"})
        self.assertEqual(lines[-2]["load_tokens"], [first])
        self.assertNotIn("synthetic-token-1", json.dumps(lines))

    def test_a_round_two_flow_runs_its_own_script_and_the_catalog_flow_gets_the_reader_s_token_alone(self):
        # Round 2: a flow names its script (flows.<flow>.script); the catalog flow reads as the checks' reader principal.
        for name, scenario in self.LOAD["scenarios"].items():
            flow = self.LOAD["flows"][scenario["flow"]]
            self.assertTrue((prod_check.LOAD_SCRIPTS / flow.get("script", "read-paths.js")).is_file(), name)
        fake, ran = self.k6()
        code, lines = run(["load-test", '{"scenario": "listing_steps"}'], k6=fake)
        self.assertEqual(code, 0, lines)
        self.assertEqual(ran[0][-1], str(prod_check.LOAD_SCRIPTS / "services.js"))
        self.assertNotIn("CATALOG_TOKEN", self.k6_env)
        seen = []

        def urlopen(request, timeout):
            seen.append(request.full_url)
            return Answer(json.dumps({"access_token": "tok-123"}).encode())

        fake, ran = self.k6()
        code, lines = run(["load-test", '{"scenario": "catalog_steps"}'], k6=fake, clients={"ssm": Ssm(CLIENT)}, urlopen=urlopen)
        self.assertEqual(code, 0, lines)
        self.assertEqual(seen, [CLIENT["token_uri"]])
        self.assertEqual({key: self.k6_env[key] for key in ("CATALOG_URI", "CATALOG_WAREHOUSE", "CATALOG_TOKEN")},
                         {"CATALOG_URI": CLIENT["catalog_uri"], "CATALOG_WAREHOUSE": "wh", "CATALOG_TOKEN": "tok-123"})
        self.assertNotIn("tok-123", json.dumps(lines))

    def test_the_login_flow_gets_the_load_clients_alone_and_stops_without_them(self):
        # Round 2, slice B: the identity config task's slot (identity.secrets.load_clients) goes to k6's environment.
        slot = CONTRACT["identity"]["secrets"]["load_clients"]
        clients = json.dumps({"token_url": "https://issuer.invalid/oauth/v2/token", "clients": [{"client_id": "c1", "client_secret": "synthetic-secret-1"}]})
        fake, ran = self.k6()
        code, lines = run(["load-test", '{"scenario": "identity_steps"}'], k6=fake, clients={"secretsmanager": Secrets({slot: clients})})
        self.assertEqual(code, 0, lines)
        self.assertEqual(self.k6_env["IDENTITY_LOAD"], clients)
        self.assertNotIn("synthetic-secret-1", json.dumps(lines))
        for held in ({}, {slot: json.dumps({"token_url": "x", "clients": []})}):
            fake, ran = self.k6()
            code, lines = run(["load-test", '{"scenario": "identity_steps"}'], k6=fake, clients={"secretsmanager": Secrets(held)})
            self.assertEqual((code, ran), (prod_check.FAILED, []), held)
            self.assertIn("load clients", lines[-1]["unfinished"])

    def test_the_login_page_flow_gets_the_member_app_from_the_sign_in_parameter(self):
        # Round 3: the app named by gongzzang_app.client_result, its id and redirect beside the issuer, for k6 alone.
        name = CONTRACT["gongzzang_app"]["client_result"].removesuffix("_client_id")
        app = {"client_id": "synthetic-client", "redirect_uri": "https://web.invalid/auth/callback"}
        env = {**ENV, "SIGN_IN_ISSUER": "issuer.invalid", "SIGN_IN_PARAMETER": "/p/identity-sign-in-probe"}
        ssm = SignInParameter({name: app, "console": {"client_id": "other", "redirect_uri": "https://console.invalid/"}})
        fake, ran = self.k6()
        code, lines = run(["load-test", '{"scenario": "login_page_steps"}'], k6=fake, clients={"ssm": ssm}, env=env)
        self.assertEqual(code, 0, lines)
        self.assertEqual(ssm.asked, ["/p/identity-sign-in-probe"])
        self.assertEqual(json.loads(self.k6_env["SIGN_IN_APP"]), {"issuer": "issuer.invalid", **app})
        fake, ran = self.k6()
        code, lines = run(["load-test", '{"scenario": "login_page_steps"}'], k6=fake, clients={"ssm": SignInParameter({})}, env=env)
        self.assertEqual((code, ran), (prod_check.FAILED, []))
        self.assertIn("names no app", lines[-1]["unfinished"])

    def test_the_signed_in_gongzzang_flow_gets_its_members_and_the_site_s_access_alone_and_stops_without_them(self):
        # Round 3: the load members' login names, their one password and the site's Access token.
        slots = CONTRACT["identity"]["secrets"]
        members, access = slots["load_members"], CONTRACT["gongzzang_app"]["load_access_secret"]
        name = CONTRACT["gongzzang_app"]["client_result"].removesuffix("_client_id")
        env = {**ENV, "SIGN_IN_ISSUER": "issuer.invalid", "SIGN_IN_PARAMETER": "/p/identity-sign-in-probe"}
        ssm = SignInParameter({name: {"client_id": "synthetic-client", "redirect_uri": "https://web.invalid/auth/callback"}})
        load = CONTRACT["identity"]["synthetic_members"]["load"]
        names = [f"{load['username_prefix']}{number}" for number in range(1, self.LOAD["flows"]["gongzzang_member"]["members"] + 1)]
        held = {members: json.dumps({"password": "synthetic-password"}),
                access: json.dumps({"client_id": "synthetic-access.access", "client_secret": "synthetic-access-secret"})}
        fake, ran = self.k6()
        code, lines = run(["load-test", '{"scenario": "gongzzang_steps"}'], k6=fake, clients={"ssm": ssm, "secretsmanager": Secrets(held)}, env=env)
        self.assertEqual(code, 0, lines)
        self.assertEqual(json.loads(self.k6_env["GONGZZANG_LOAD"]), {
            "site": "https://web.invalid", "members": names,
            "password": "synthetic-password", "access": {"client_id": "synthetic-access.access", "client_secret": "synthetic-access-secret"}})
        for secret in ("synthetic-password", "synthetic-access-secret"):
            self.assertNotIn(secret, json.dumps(lines))
        # A deploy's last look signs in as the one member who has not verified who they are.
        fake, ran = self.k6()
        code, lines = run(["load-test", '{"scenario": "gongzzang_smoke"}'], k6=fake, clients={"ssm": ssm, "secretsmanager": Secrets(held)}, env=env)
        self.assertEqual(code, 0, lines)
        self.assertEqual(json.loads(self.k6_env["GONGZZANG_LOAD"])["members"], [CONTRACT["identity"]["synthetic_members"]["check"]])
        for missing, says in ((access, "Access service token"), (members, "password")):
            fake, ran = self.k6()
            partial = {key: value for key, value in held.items() if key != missing}
            code, lines = run(["load-test", '{"scenario": "gongzzang_steps"}'], k6=fake,
                              clients={"ssm": ssm, "secretsmanager": Secrets(partial)}, env=env)
            self.assertEqual((code, ran), (prod_check.FAILED, []), missing)
            self.assertIn(says, lines[-1]["unfinished"])

    def test_the_first_instance_prints_the_services_and_the_database_s_minutes_and_a_failed_read_keeps_the_run(self):
        # Round 3 watch: after settle_seconds, each watched service's and the database's metrics over the run.
        watch = self.LOAD["watch"]
        cloudwatch = WatchedMetrics()
        slept = []
        fake, _ = self.k6()
        code, lines = run(["load-test", '{"scenario": "member_steps"}'], k6=fake, clients={"cloudwatch": cloudwatch}, slept=slept)
        self.assertEqual(code, 0, lines)
        self.assertEqual(slept, [watch["settle_seconds"]])
        asked = [(query["MetricStat"]["Metric"]["Namespace"], query["MetricStat"]["Metric"]["MetricName"],
                  {d["Name"]: d["Value"] for d in query["MetricStat"]["Metric"]["Dimensions"]}) for query in cloudwatch.asked]
        self.assertIn(("AWS/RDS", "DatabaseConnections", {"DBInstanceIdentifier": CONTRACT["database"]["identifier"]}), asked)
        self.assertIn(("AWS/ECS", "CPUUtilization",
                       {"ClusterName": CONTRACT["ecs"]["cluster"], "ServiceName": CONTRACT["identity"]["service"]["name"]}), asked)
        self.assertEqual(len(asked), len(watch["services"]) * len(watch["service_metrics"]) + len(watch["database_metrics"]))
        rows = [line for line in lines if "watch" in line]
        self.assertEqual(len(rows), len(asked))
        self.assertEqual((lines[-2]["watch_rows"], lines[-2]["watch_error"]), (len(asked), None))
        # A later instance reads none; a read that fails is the verdict's, beside the k6 rows.
        fake, _ = self.k6()
        code, lines = run(["load-test", '{"scenario": "ramp", "instance": 1}'], k6=fake, clients={"cloudwatch": WatchedMetrics()})
        self.assertEqual((code, lines[-2]["watch_rows"]), (0, 0))
        fake, _ = self.k6()
        code, lines = run(["load-test", '{"scenario": "smoke"}'], k6=fake, clients={"cloudwatch": WatchedMetrics(failing=True)})
        self.assertEqual(code, 0, lines)
        self.assertEqual((lines[-2]["slo_held"], lines[-2]["watch_error"]), (True, "OSError: throttled"))

    def low_memory(self, **metrics):
        self.clock, cloudwatch = [0.0], WatchedMetrics(**metrics)
        context = prod_check.Context(ENV, CONTRACT, client=lambda name: {"cloudwatch": cloudwatch}[name], now=lambda: self.clock[0])
        return cloudwatch, *prod_check.low_memory(CONTRACT, context)

    def test_it_stops_once_the_database_s_free_memory_is_under_the_alarm_s_floor(self):
        floor = CONTRACT["alarms"]["database"]["freeable_memory_floor_mb"] * 1024**2
        cloudwatch, stop, seen = self.low_memory(value=floor, at="1970-01-01 00:00:00+00:00")
        # Asked at every sample, it reads once a minute; at the floor it goes on.
        self.assertEqual((stop(), len(cloudwatch.asked)), (False, 0))
        self.clock[0] = 60.0
        self.assertEqual((stop(), stop(), len(cloudwatch.asked), seen), (False, False, 1, {}))
        # A minute that cannot be read does not stop it, and the next is asked.
        self.clock[0], cloudwatch.failing = 120.0, True
        self.assertEqual((stop(), seen), (False, {"error": "OSError: throttled"}))
        self.clock[0], cloudwatch.failing, cloudwatch.value = 180.0, False, floor - 1024**2
        self.assertTrue(stop())
        self.assertIn("255 MB free at", seen["stopped"])

    def test_it_stops_when_no_new_value_was_to_be_read_for_five_minutes(self):
        for metrics in ({"failing": True}, {"value": None}, {"value": 1e12, "at": "1970-01-01 00:00:00+00:00"}):
            _, stop, seen = self.low_memory(**metrics)
            answers = []
            for self.clock[0] in range(60, 420, 60):
                answers.append(stop())
            self.assertEqual(answers, [False] * 5 + [True], metrics)
            self.assertEqual(seen["stopped"], "no value read for 360 seconds")

    def test_a_run_asked_for_by_hand_alone_is_stopped(self):
        # A deploy's sign-in proof is the same check with no run's name: low memory must not turn the deploy red.
        for args, stops in (({}, False), ({"run": "prod-check-1"}, True)):
            fake, _ = self.k6()
            code, lines = run(["load-test", json.dumps({"scenario": "smoke", **args})], k6=fake, clients={"s3": S3()})
            self.assertEqual((code, callable(self.k6_stop), lines[-2]["database_memory"]), (0, stops, {} if stops else None))

    def test_a_run_name_is_the_launcher_s_execution_name(self):
        for run_name in ("x", "prod-check-", "prod-check-1 x", "prod-check-1\nx", 5):
            fake, ran = self.k6()
            code, _ = run(["load-test", json.dumps({"scenario": "smoke", "run": run_name})], k6=fake)
            self.assertEqual((code, ran), (prod_check.REFUSED, []), run_name)

    def test_crossed_thresholds_and_a_spent_budget_are_results_and_anything_else_fails(self):
        for k6_exit in (99, 105, 108):
            fake, _ = self.k6(code=k6_exit, held=False)
            code, lines = run(["load-test", '{"scenario": "smoke"}'], k6=fake)
            self.assertEqual((code, lines[-2]["slo_held"], lines[-2]["k6_exit"]), (0, False, k6_exit))
        fake, _ = self.k6(code=107, write=False)
        code, lines = run(["load-test", '{"scenario": "smoke"}'], k6=fake)
        self.assertEqual(code, prod_check.FAILED)
        self.assertIn("k6 exited 107", lines[-1]["unfinished"])

    def test_it_refuses_a_scenario_or_a_fan_out_the_contract_does_not_declare(self):
        instances = self.LOAD["scenarios"]["ramp"]["instances"]
        for args in ({}, {"scenario": "nope"}, {"scenario": "ramp", "instances": instances + 1},
                     {"scenario": "ramp", "instance": instances, "instances": instances},
                     {"scenario": "ramp", "start_at": 1}, {"scenario": "ramp", "script": "x.js"}):
            fake, ran = self.k6()
            code, lines = run(["load-test", json.dumps(args)], k6=fake)
            self.assertEqual(code, prod_check.REFUSED, args)
            self.assertEqual(ran, [], args)


if __name__ == "__main__":
    unittest.main()
