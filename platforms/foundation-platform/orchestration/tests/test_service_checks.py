"""The host's service checks (root ADR-0209): what scripts/ops/service-checks.py measures and writes.

The hostnames come from the gateways' contract, the CI trend from root ADR-0203's own script, and
the file it writes has exactly the shape foundation-api reads (the example both sides test with).
"""

import importlib.util
import json
import pathlib
import tempfile
import unittest
from datetime import datetime, timedelta, timezone

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
REPOSITORY = PLATFORM.parents[1]
EXAMPLE = PLATFORM / "services/foundation-api/src/routes/data_catalog/service-checks.example.json"


def load(path, name):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


checks = load(PLATFORM / "scripts/ops/service-checks.py", "service_checks")
ci_budget = load(REPOSITORY / "scripts/ci/ci_time_budget.py", "ci_time_budget")


def shape(value):
    """Keys all the way down; a list's shape is its first item's."""
    if isinstance(value, dict):
        return {key: shape(item) for key, item in value.items()}
    if isinstance(value, list):
        return [shape(value[0])] if value else []
    return None


class Edge(unittest.TestCase):
    def test_hostnames_are_the_three_gateways_live_names_from_the_contract(self):
        contract = json.loads((PLATFORM / "config/r2-connections.contract.json").read_text(encoding="utf-8"))
        names = checks.hostnames()
        self.assertEqual(len(names), len(set(names)))
        for gateway in ("parcel_by_pnu_gateway", "building_by_pnu_gateway", "vector_tile_gateway"):
            self.assertIn(contract[gateway]["public_hostname"], names)
            for alias in contract[gateway]["public_hostname_aliases"]:
                self.assertIn(alias, names)
        self.assertNotIn(contract["map_edit_gateway"]["public_hostname"], names)
        self.assertFalse(any("preview" in name for name in names), "previews are not what visitors reach")

    def test_colo_is_read_from_the_trace(self):
        self.assertEqual(checks.colo_of("fl=1\nh=x\nip=192.0.2.1\ncolo=SEA\nhttp=http/2\n"), "SEA")
        self.assertIsNone(checks.colo_of("fl=1\nh=x\n"))

    def test_a_hostname_behind_the_front_door_is_entered_at_cloudfronts_pop(self):
        # Root ADR-0461: through CloudFront the trace's colo is where CloudFront entered Cloudflare.
        class Answer:
            def __init__(self, pop):
                self.headers = {"x-amz-cf-pop": pop} if pop else {}

            def __enter__(self):
                return self

            def __exit__(self, *_):
                return False

            def read(self):
                return b"fl=1\ncolo=ICN\n"

        original = checks.urllib.request.urlopen
        self.addCleanup(setattr, checks.urllib.request, "urlopen", original)
        for pop, entry in (("ICN57-P5", "ICN57-P5"), (None, "ICN")):
            checks.urllib.request.urlopen = lambda *_args, pop=pop, **_kwargs: Answer(pop)
            self.assertEqual(checks.trace("h")[1], entry)

    def test_percentiles_are_nearest_rank_and_the_colo_is_the_most_common(self):
        answers = iter([(t, "SEA" if t < 900 else "ICN") for t in (100, 200, 300, 400, 500, 600, 700, 800, 900, 1000)])
        host = checks.measure_host("h", lambda _host: next(answers))
        self.assertEqual((host["p50_ms"], host["p95_ms"], host["colo"], host["samples"]), (500, 1000, "SEA", 10))
        self.assertIsNone(host["error"])

    def test_a_failed_sample_is_counted_and_all_failing_is_an_error(self):
        def refuse(_host):
            raise TimeoutError("timed out")

        host = checks.measure_host("h", refuse, samples=3)
        self.assertEqual((host["samples"], host["failed_samples"], host["p50_ms"]), (0, 3, None))
        self.assertIn("timed out", host["error"])


class CiTrend(unittest.TestCase):
    NOW = datetime(2026, 10, 14, 6, tzinfo=timezone.utc)  # a Wednesday

    def run_day(self, day, minutes):
        start = day + timedelta(hours=10)
        return {
            "name": "CI", "head_sha": f"{day:%m%d}", "head_branch": "b", "conclusion": "success",
            "run_started_at": start.isoformat(), "updated_at": (start + timedelta(minutes=minutes)).isoformat(),
        }

    def measure(self, store, remaining):
        fetched = []

        class Fake:
            week_start = staticmethod(ci_budget.week_start)
            group_attempts = staticmethod(ci_budget.group_attempts)
            weekly_trend = staticmethod(ci_budget.weekly_trend)

            @staticmethod
            def fetch_runs(_repo, day, _end, _token):
                fetched.append(day)
                return [CiTrend.run_day(self, day, 12)]

        result = checks.measure_ci(store, self.NOW, Fake, "owner/repo", 10.0, remaining=lambda: remaining)
        return result, fetched

    def test_days_are_fetched_newest_first_and_a_week_is_reported_only_when_whole(self):
        with tempfile.TemporaryDirectory() as tmp:
            store = pathlib.Path(tmp)
            result, fetched = self.measure(store, remaining=60)
            # Every day of the eight weeks and the Monday after; the current week is not asked for.
            self.assertEqual(len(fetched), checks.CI_WEEKS * 7 + 1)
            self.assertEqual(fetched, sorted(fetched, reverse=True))
            self.assertEqual(len(result["weeks"]), checks.CI_WEEKS)
            self.assertEqual(result["weeks"][-1]["week_start"], "2026-10-05")
            self.assertEqual((result["weeks"][-1]["count"], result["weeks"][-1]["p50"]), (7, 12.0))
            self.assertNotIn("attempts", result["weeks"][-1])
            self.assertEqual(result["pending_days"], 0)
            # A second run asks GitHub nothing.
            _, again = self.measure(store, remaining=60)
            self.assertEqual(again, [])

    def test_the_autodeploys_share_of_the_hour_is_left_alone(self):
        with tempfile.TemporaryDirectory() as tmp:
            result, fetched = self.measure(pathlib.Path(tmp), remaining=checks.API_RESERVE + checks.REQUESTS_PER_DAY - 1)
            self.assertEqual(fetched, [])
            self.assertEqual(result["weeks"], [])
            self.assertEqual(result["pending_days"], checks.CI_WEEKS * 7 + 1)


class Host(unittest.TestCase):
    def test_the_release_makes_the_directory_the_unit_writes_and_foundation_api_mounts(self):
        directory = str(pathlib.PurePosixPath(checks.OUT).parent)
        unit = (PLATFORM / "infra/systemd/foundation-service-checks.service").read_text(encoding="utf-8")
        release = (PLATFORM / "scripts/deploy/foundation-release.sh").read_text(encoding="utf-8")
        compose = (PLATFORM / "compose.orchestration-bridge.yml").read_text(encoding="utf-8")
        self.assertIn(f"ReadWritePaths={directory}\n", unit)
        self.assertIn("OnFailure=foundation-unit-failed@%n.service", unit)
        self.assertIn(f"install -d -o foundation-platform -g foundation-platform -m 0755 {directory}\n", release)
        self.assertIn("systemctl enable --now foundation-service-checks.timer\n", release)
        self.assertIn(f"- {directory}:/run/foundation-service-checks:ro\n", compose)
        self.assertIn(
            f"FOUNDATION_PLATFORM_SERVICE_CHECKS_PATH: /run/foundation-service-checks/{pathlib.PurePosixPath(checks.OUT).name}\n",
            compose,
        )


class Security(unittest.TestCase):
    """Root ADR-0278: the open advisories, each source on its own, labels that stay the same."""

    REPOSITORY = "example-org/example-repo"
    NOW = datetime(2026, 10, 13, 2, 17, tzinfo=timezone.utc)

    @staticmethod
    def github(cargo_fails=False, run_ids=None, calls=None, main_runs=None, silent=()):
        """A fake GitHub: two alerts on one advisory and package, a failed OSV run that annotated one
        advisory (and a note that is not one), and a Cargo run that cannot be read. `main_runs`
        replaces main's runs (each list request gets those of the event it asks for), and a run in
        `silent` failed without an annotation."""
        run_ids = run_ids or {"monorepo-guard.yml": 11, "dependency-advisories.yml": 22, "codeql.yml": 33}
        alert = lambda number: {"number": number, "html_url": f"https://github.com/x/security/dependabot/{number}",
                                "dependency": {"package": {"ecosystem": "npm", "name": "example-package"}},
                                "security_advisory": {"ghsa_id": "GHSA-aaaa-bbbb-cccc", "severity": "high"}}

        def ask(path, token=None):
            if calls is not None:
                calls.append((path, token))
            if "/dependabot/alerts" in path:
                return [alert(7), alert(3)], {"github-authentication-token-expiration": "2027-10-13 00:00:00 UTC"}
            if cargo_fails and "dependency-advisories.yml" in path:
                raise OSError("timed out")
            for workflow, run_id in run_ids.items():
                if f"/workflows/{workflow}/runs" in path:
                    # CodeQL's newest verdict found no open alert.
                    runs = main_runs if main_runs is not None else [
                        {"id": run_id, "event": "schedule", "conclusion": "success" if workflow == "codeql.yml" else "failure",
                         "created_at": "2026-10-13T00:00:00Z"}]
                    event = path.split("event=")[1].split("&")[0]
                    return {"workflow_runs": [run for run in runs if run["event"] == event]}, {}
            if "/jobs" in path:
                run_id = int(path.split("/runs/")[1].split("/")[0])
                if any(run["id"] == run_id and run["conclusion"] == "success" for run in main_runs or []):
                    return {"jobs": [{"id": 1, "conclusion": "success"}]}, {}
                return {"jobs": [{"id": 1, "conclusion": "success"}, {"id": 3 if run_id in silent else 2, "conclusion": "failure"}]}, {}
            if "/check-runs/3/annotations" in path:
                return [{"title": "", "message": "Process completed with exit code 1."}], {}
            if "/check-runs/2/annotations" in path:
                return [{"title": "advisory", "message": "GHSA-dddd-eeee-ffff crates.io/example-crate"},
                        {"title": "", "message": "Node.js 20 is deprecated."},
                        {"title": "advisory", "message": "three words here"}], {}
            raise AssertionError(f"asked {path}")
        return ask

    @classmethod
    def measure(cls, ask, token=None, previous=None, remaining=60):
        return checks.measure_security(cls.REPOSITORY, token, previous, cls.NOW, ask=ask, remaining=lambda: remaining)

    def test_dependabot_is_one_finding_per_advisory_and_package_with_a_stable_link(self):
        security = self.measure(self.github(), token="t")
        dependabot = security["sources"]["dependabot"]
        self.assertTrue(dependabot["readable"])
        self.assertEqual(dependabot["findings"], [{"advisory": "GHSA-aaaa-bbbb-cccc", "package": "npm/example-package",
                                                   "severity": "high", "link": "https://github.com/x/security/dependabot/3"}])
        self.assertEqual(security["token_expires_at"], "2027-10-13 00:00:00 UTC")

    def test_without_the_token_dependabot_says_so_and_the_ratchets_still_report(self):
        calls = []
        security = self.measure(self.github(calls=calls))
        self.assertEqual(security["sources"]["dependabot"]["reason"], "no-token")
        self.assertTrue(security["sources"]["osv-ratchet"]["readable"])
        self.assertFalse(any("/dependabot/" in path for path, _ in calls))

    def test_the_ratchets_are_read_anonymously_from_their_failed_jobs_annotations(self):
        calls = []
        osv = self.measure(self.github(calls=calls), token="t")["sources"]["osv-ratchet"]
        self.assertEqual([(f["advisory"], f["package"]) for f in osv["findings"]],
                         [("GHSA-dddd-eeee-ffff", "crates.io/example-crate")])
        self.assertEqual(osv["findings"][0]["link"],
                         "https://github.com/example-org/example-repo/actions/workflows/monorepo-guard.yml?query=branch%3Amain")
        self.assertFalse(any("/check-runs/1/" in path for path, _ in calls), "a job that passed is not asked")
        self.assertTrue(all(token is None for path, token in calls if "/dependabot/" not in path))

    def test_a_run_already_read_is_not_read_again(self):
        first = self.measure(self.github())
        calls = []
        again = self.measure(self.github(calls=calls), previous=first)
        self.assertEqual(again["sources"]["osv-ratchet"], first["sources"]["osv-ratchet"])
        self.assertFalse(any("/jobs" in path or "check-runs" in path for path, _ in calls), calls)

    def test_one_source_that_fails_leaves_the_others_and_says_why(self):
        sources = self.measure(self.github(cargo_fails=True), token="t")["sources"]
        self.assertEqual((sources["cargo-advisories"]["readable"], sources["cargo-advisories"]["reason"]),
                         (False, "github-error"))
        self.assertIn("timed out", sources["cargo-advisories"]["error"])
        self.assertTrue(sources["osv-ratchet"]["readable"] and sources["dependabot"]["readable"])

    def test_a_source_that_cannot_be_read_keeps_what_it_last_knew(self):
        known = self.measure(self.github(), token="t")
        later = self.measure(self.github(cargo_fails=True, run_ids={"monorepo-guard.yml": 12}), token="t", previous=known)
        # The OSV run is new and its jobs are asked again; the failed Cargo read keeps the last findings.
        self.assertEqual(later["sources"]["cargo-advisories"]["findings"], known["sources"]["cargo-advisories"]["findings"])
        broken = self.measure(lambda path, token=None: (_ for _ in ()).throw(OSError("down")), token="t", previous=known)
        self.assertEqual(broken["sources"]["osv-ratchet"]["findings"], known["sources"]["osv-ratchet"]["findings"])
        self.assertFalse(broken["sources"]["osv-ratchet"]["readable"])

    def test_the_autodeploys_share_of_the_hour_is_left_alone(self):
        previous = self.measure(self.github())
        calls = []
        short = self.measure(self.github(calls=calls), previous=previous,
                             remaining=checks.API_RESERVE + checks.SECURITY_REQUESTS - 1)
        self.assertEqual(calls, [])
        self.assertEqual(short["sources"]["osv-ratchet"], previous["sources"]["osv-ratchet"])

    def test_the_token_is_never_written(self):
        security = self.measure(self.github(), token="secret-value-123")
        self.assertNotIn("secret-value-123", json.dumps(security))


class SecurityVerdictIsTheWholeTreeRun(unittest.TestCase):
    """Root ADR-0628: a push to main, a pull request and a merge group judge only the advisories their
    own change brings (root ADR-0414), so main's verdict is its newest nightly or manual run, the runs
    that scan the whole tree. 2026-12-01 seven advisories published on code main already had turned
    every push run red and the host refused every deploy; now a push stays green, and a green push
    must not announce those advisories as fixed."""

    REPOSITORY = Security.REPOSITORY
    ADVISORY = ("GHSA-dddd-eeee-ffff", "crates.io/example-crate")
    RED_NIGHTLY = {"id": 10, "event": "schedule", "conclusion": "failure", "created_at": "2026-12-01T21:17:00Z"}

    def osv(self, previous=None, remaining=60, **fake):
        security = checks.measure_security(self.REPOSITORY, None, previous, Security.NOW,
                                           ask=Security.github(**fake), remaining=lambda: remaining)
        return security["sources"]["osv-ratchet"]

    def pairs(self, source):
        return [(f["advisory"], f["package"]) for f in source["findings"]]

    def test_a_green_push_after_a_red_nightly_does_not_resolve_the_advisory(self):
        push = {"id": 44, "event": "push", "conclusion": "success", "created_at": "2026-12-02T03:00:00Z"}
        calls = []
        source = self.osv(main_runs=[push, self.RED_NIGHTLY], calls=calls)
        self.assertEqual((self.pairs(source), source["run_id"]), ([self.ADVISORY], 10))
        lists = [path for path, _ in calls if "monorepo-guard.yml/runs" in path]
        self.assertEqual(sorted(path.split("event=")[1].split("&")[0] for path in lists), ["schedule", "workflow_dispatch"])
        self.assertFalse(any("status=failure" in path or "/pulls/" in path for path, _ in calls),
                         "no change's run is asked: it judged only its change")

    def test_a_manual_run_after_the_fix_resolves_it_before_the_next_nightly(self):
        manual = {"id": 45, "event": "workflow_dispatch", "conclusion": "success", "created_at": "2026-12-02T04:00:00Z"}
        source = self.osv(main_runs=[manual, self.RED_NIGHTLY])
        self.assertEqual((source["findings"], source["run_id"]), ([], 45))

    def test_a_main_run_that_failed_before_the_ratchet_spoke_does_not_resolve_an_advisory(self):
        broken = {"id": 46, "event": "schedule", "conclusion": "failure", "created_at": "2026-12-02T21:17:00Z"}
        source = self.osv(main_runs=[broken, self.RED_NIGHTLY], silent={46})
        self.assertEqual((self.pairs(source), source["run_id"]), ([self.ADVISORY], 10))

    def test_only_pushes_on_main_is_no_verdict(self):
        push = {"id": 44, "event": "push", "conclusion": "failure", "created_at": "2026-12-02T03:00:00Z"}
        source = self.osv(main_runs=[push])
        self.assertEqual((source["readable"], source["reason"]), (False, "no-run"))

    def test_runs_past_the_hour_s_budget_wait_for_the_next_hour(self):
        green = {"id": 9, "event": "schedule", "conclusion": "success", "created_at": "2026-11-30T21:17:00Z"}
        runs = [self.RED_NIGHTLY, green]
        # Budget left for the lists but not for a new run: the older green verdict stands, the red one waits.
        first = checks.ratchet(self.REPOSITORY, "monorepo-guard.yml", None, None, Security.github(main_runs=runs),
                               lambda: checks.API_RESERVE + checks.RUN_REQUESTS - 1)
        self.assertEqual((first["findings"], first["verdicts"]), ([], [{"run_id": 9, "findings": []}]))
        later = self.osv(previous={"sources": {"osv-ratchet": first}}, main_runs=runs)
        self.assertEqual(self.pairs(later), [self.ADVISORY])
        calls = []
        again = checks.ratchet(self.REPOSITORY, "monorepo-guard.yml", None, later,
                               Security.github(main_runs=runs, calls=calls), lambda: 60)
        self.assertEqual(again["findings"], later["findings"])
        self.assertFalse(any("/jobs" in path for path, _ in calls), "a run already read")


class MainHealth(unittest.TestCase):
    """Main's newest verdict (root ADR-0554): 2026-11-14..18 the red nightly reached no one."""

    REPOSITORY = "example-org/example-repo"
    NOW = datetime(2026, 11, 21, 8, 41, tzinfo=timezone.utc)
    GREEN = {"id": 30, "event": "schedule", "conclusion": "success"}
    RED = {"id": 20, "event": "schedule", "conclusion": "failure"}
    BLIND = {"id": 40, "event": "schedule", "conclusion": "failure"}
    VERDICT = [{"title": "main-red-count", "message": "2"},
               {"title": "main-red", "message": '{"workflow": "Foundation Platform CI", "job": "Postgres integration tests"}'},
               {"title": "main-red", "message": '{"workflow": "CI", "job": "Rust"}'},
               {"title": "main-red", "message": "not json"}]
    UNREADABLE = [{"title": "main-health-unreadable", "message": "gh api repos: HTTP 502"}]

    def measure(self, *runs, previous=None, calls=None, remaining=10**4, fails=False):
        def ask(path, token):
            self.assertIsNone(token)
            if calls is not None:
                calls.append(path)
            if fails:
                raise OSError("timed out")
            if "/workflows/main-health.yml/runs" in path:
                return {"workflow_runs": list(runs)}, {}
            if path.endswith("/jobs?per_page=100"):
                run_id = int(path.split("/runs/")[1].split("/")[0])
                return {"jobs": [{"id": run_id * 10, "name": "Main health", "conclusion": "failure"}]}, {}
            if "/check-runs/" in path:
                return (self.VERDICT if path.split("/check-runs/")[1].startswith("200") else self.UNREADABLE), {}
            raise AssertionError(path)
        return checks.measure_main(self.REPOSITORY, previous, self.NOW, ask, lambda: remaining)

    def test_a_green_run_is_nothing_red_in_one_request(self):
        calls = []
        main = self.measure(self.GREEN, self.RED, calls=calls)
        self.assertEqual((main["readable"], main["red_jobs"], main["jobs"], main["run_id"]), (True, 0, [], 30))
        self.assertEqual(len(calls), 1)

    def test_a_red_run_names_its_count_and_jobs(self):
        main = self.measure(self.RED)
        self.assertEqual(main["red_jobs"], 2)
        self.assertEqual(main["jobs"], [{"workflow": "CI", "job": "Rust"},
                                        {"workflow": "Foundation Platform CI", "job": "Postgres integration tests"}])
        self.assertEqual(main["link"], "https://github.com/example-org/example-repo/actions/workflows/main-health.yml")

    def test_a_run_without_a_verdict_keeps_what_was_known(self):
        known = self.measure(self.RED)
        main = self.measure(self.BLIND, self.RED, previous=known)
        self.assertEqual((main["readable"], main["reason"], main["red_jobs"]), (False, "no-verdict", 2))

    def test_a_run_already_read_is_not_read_again(self):
        known = self.measure(self.RED)
        calls = []
        main = self.measure(self.RED, previous=known, calls=calls)
        self.assertEqual((main["red_jobs"], len(calls)), (2, 1))

    def test_github_unreadable_or_no_budget_keeps_what_was_known(self):
        known = self.measure(self.RED)
        for main in (self.measure(self.GREEN, previous=known, fails=True),
                     self.measure(self.GREEN, previous=known, remaining=checks.API_RESERVE)):
            self.assertEqual((main["readable"], main["reason"], main["red_jobs"]), (False, "github-error", 2))

    def test_a_pull_request_run_says_nothing(self):
        main = self.measure({"id": 50, "event": "pull_request", "conclusion": "success"})
        self.assertEqual((main["readable"], main["reason"]), (False, "no-verdict"))


class RepositoryDrift(unittest.TestCase):
    """The daily repository drift job's verdict (root ADR-0570): its own job, beside the Cargo check."""

    REPOSITORY = "example-org/example-repo"
    NOW = datetime(2026, 11, 21, 8, 41, tzinfo=timezone.utc)
    DRIFT = [{"title": "repository-drift-count", "message": "1"},
             {"title": "repository-drift", "message": "settings: has_issues is True, declared False"}]

    def measure(self, cargo: str, drift: str, previous=None, run_conclusion: str = "failure"):
        def ask(path, token):
            if "/workflows/dependency-advisories.yml/runs" in path:
                return {"workflow_runs": [{"id": 7, "event": "schedule", "conclusion": run_conclusion}]}, {}
            if path.endswith("/jobs?per_page=100"):
                return {"jobs": [{"id": 70, "name": "Cargo advisories", "conclusion": cargo},
                                 {"id": 71, "name": "Repository drift and Renovate pulse", "conclusion": drift}]}, {}
            if path.endswith("/check-runs/71/annotations?per_page=100"):
                return self.DRIFT, {}
            raise AssertionError(path)
        return checks.measure_report(self.REPOSITORY, checks.REPORTS["repository"], previous, self.NOW, ask, lambda: 10**4)

    def test_drift_is_named(self):
        part = self.measure("success", "failure")
        self.assertEqual((part["readable"], part["finding_count"], part["findings"]),
                         (True, 1, ["settings: has_issues is True, declared False"]))
        self.assertEqual(part["link"], "https://github.com/example-org/example-repo/actions/workflows/dependency-advisories.yml")

    def test_an_advisory_alone_is_no_drift(self):
        # The Cargo check failed (an advisory, the security source's business); the drift job passed.
        part = self.measure("failure", "success")
        self.assertEqual((part["readable"], part["finding_count"]), (True, 0))

    def test_a_skipped_drift_job_is_no_verdict(self):
        part = self.measure("success", "skipped")
        self.assertEqual((part["readable"], part["reason"]), (False, "no-verdict"))


class File(unittest.TestCase):
    def test_the_written_file_has_the_shape_foundation_api_reads(self):
        example = json.loads(EXAMPLE.read_text(encoding="utf-8"))
        with tempfile.TemporaryDirectory() as tmp:
            out = pathlib.Path(tmp) / "service-checks.json"
            edge = checks.measure_edge(["h"], ask=lambda _host: (12.0, "ICN"))
            with tempfile.TemporaryDirectory() as store:
                ci = CiTrend("test_days_are_fetched_newest_first_and_a_week_is_reported_only_when_whole").measure(pathlib.Path(store), 60)[0]
            security = Security.measure(Security.github(cargo_fails=True), token="t")
            main = MainHealth().measure(MainHealth.RED)
            repository = RepositoryDrift().measure("success", "failure")
            checks.write_atomically(out, {"schema_version": 1, "checked_at": edge["checked_at"], "edge": edge, "ci": ci,
                                          "security": security, "main": main, "repository": repository})
            written = json.loads(out.read_text(encoding="utf-8"))
            self.assertEqual(shape(written), shape(example))
            self.assertEqual(list(pathlib.Path(tmp).iterdir()), [out], "no temporary file is left")


if __name__ == "__main__":
    unittest.main()
