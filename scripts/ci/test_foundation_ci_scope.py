from __future__ import annotations

import copy
import io
import json
import re
import subprocess
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

import foundation_ci_scope as scope


REPO_ROOT = Path(__file__).resolve().parents[2]
FOUNDATION_WORKFLOW = REPO_ROOT / ".github" / "workflows" / "foundation-ci.yml"


def pnpm_caches_without_pnpm(workflow: str) -> list[str]:
    """Jobs that cache pnpm (setup-node, or the pnpm store steps of root ADR-0269) but never run pnpm.

    setup-node saves the pnpm store in its post step on main whenever the key is new; a job
    that created no store then fails with "Path(s) specified ... do(es) not exist". That made
    main's `rust-quality` red after its pnpm suites moved to `suites` (root ADR-0199)."""
    body = workflow[workflow.index("\njobs:\n") :]
    jobs = re.split(r"(?m)^  (?=[a-z0-9-]+:\s*$)", body)[1:]
    runs_pnpm = re.compile(r"(?m)(^\s+(run: )?pnpm |--part suites\b|cargo xtask verify foundation\s*$)")
    return [
        job.split(":", 1)[0]
        for job in jobs
        if re.search(r"(?m)^\s+(cache: pnpm|- name: (Restore|Save) pnpm store)\s*$", job) and not runs_pnpm.search(job)
    ]


class FoundationCiScopeTest(unittest.TestCase):
    def test_each_gate_covers_every_independent_witness(self) -> None:
        witnesses = {
            "boundary-slice": (
                "scripts/tiles/boundary-slice-proof.sh",
                "platforms/foundation-platform/migrations/20260819030646_project_industrial_complex_boundaries_into_postgis.sql",
                "platforms/foundation-platform/services/foundation-outbox-publisher/src/industrial_complex_boundary_static_release_publish.rs",
                "platforms/foundation-platform/crates/foundation-outbox/src/object_storage/file.rs",
                "platforms/foundation-platform/crates/catalog/catalog-domain/src/vector_tile.rs",
            ),
            "kafka-integration": (
                "tools/xtask/src/live.rs",
                "platforms/foundation-platform/docker/kafka-live.compose.yml",
                "platforms/foundation-platform/crates/foundation-outbox/src/kafka_broadcaster.rs",
                "platforms/foundation-platform/schemas/foundation-platform.catalog.collection-raw-written.v1.avsc",
            ),
            "compose-smoke": (
                "platforms/foundation-platform/.dockerignore",
                "platforms/foundation-platform/docker-compose.yml",
                "platforms/foundation-platform/infra/compose/bootstrap-foundation.sql",
                "platforms/foundation-platform/migrations/20260719000001_foundation_platform_schema.sql",
                "platforms/foundation-platform/services/foundation-api/Dockerfile",
            ),
            "spark-runtime": (
                "scripts/verify/foundation-spark-runtime.sh",
                "platforms/foundation-platform/compose.lakehouse.yml",
                "platforms/foundation-platform/infra/lakehouse/contracts/lakehouse-engine.contract.json",
                "platforms/foundation-platform/infra/lakehouse/spark/tests/test_gold_rebuild_iceberg.py",
                "platforms/foundation-platform/infra/lakehouse/spark/jobs/gold_rebuild.py",
            ),
            "static-release-toolchain-windows": (
                "platforms/foundation-platform/config/static-release-toolchain.contract.json",
                "scripts/tiles/static_release_toolchain_contract.py",
                "platforms/foundation-platform/crates/publisher/foundation-publisher-tiles/src/static_release_toolchain.rs",
                "platforms/foundation-platform/services/foundation-outbox-publisher/src/main.rs",
            ),
            "dagster-observe": (
                "scripts/verify/foundation-dagster-observe.sh",
                "platforms/foundation-platform/orchestration/dagster/Dockerfile",
                "platforms/foundation-platform/orchestration/jobs.v1.json",
                "platforms/foundation-platform/docs/catalog/pipeline-graph.v1.json",
                "platforms/foundation-platform/orchestration/tests/fixtures/airflow-recorded-day.json",
            ),
        }

        self.assertEqual(set(witnesses), set(scope.GATES))
        for gate, paths in witnesses.items():
            with self.subTest(gate=gate):
                self.assertTrue(all(gate in scope.classify_paths([path]) for path in paths))

    def test_unrelated_product_change_selects_no_heavy_gate(self) -> None:
        self.assertEqual(
            scope.classify_paths(["products/gongzzang/apps/web/src/app/page.tsx"]),
            set(),
        )

    def test_any_lockfile_and_the_workflow_select_every_gate(self) -> None:
        for path in (
            "Cargo.lock",
            "platforms/foundation-platform/Cargo.lock",
            "services/example/pnpm-lock.yaml",
            ".github/workflows/foundation-ci.yml",
        ):
            with self.subTest(path=path):
                self.assertEqual(scope.classify_paths([path]), set(scope.GATES))

    def test_manual_dispatch_and_uncomparable_push_fail_open_to_all_gates(self) -> None:
        self.assertEqual(
            scope.selected_gates(event_name="workflow_dispatch", base="", head=""),
            set(scope.GATES),
        )
        self.assertEqual(
            scope.selected_gates(event_name="push", base="0" * 40, head="deadbeef"),
            set(scope.GATES),
        )

    def test_a_pull_request_leaves_the_boundary_slice_to_the_merge_queue(self) -> None:
        boundary = ["scripts/tiles/boundary-slice-proof.sh"]
        for event_name in ("merge_group", "push"):
            with self.subTest(event_name=event_name):
                self.assertIn(
                    "boundary-slice",
                    scope.selected_gates(event_name=event_name, base="a" * 40, head="b" * 40, paths=boundary),
                )
        self.assertNotIn(
            "boundary-slice",
            scope.selected_gates(event_name="pull_request", base="a" * 40, head="b" * 40, paths=boundary),
        )
        # Root ADR-0580 (amended): a pull request leaves every gate to the merge queue, even when a
        # lock change selects them all; the merge group still runs them all. Revision 2026-12-03: all but
        # the Spark runtime tests, which a path of their own rule runs on the pull request.
        self.assertEqual(scope.MERGE_QUEUE_ONLY, set(scope.GATES) - {"spark-runtime"})
        self.assertEqual(
            scope.selected_gates(event_name="pull_request", base="a" * 40, head="b" * 40, paths=["Cargo.lock"]),
            set(),
        )
        self.assertEqual(
            scope.selected_gates(event_name="merge_group", base="a" * 40, head="b" * 40, paths=["Cargo.lock"]),
            set(scope.GATES),
        )

    def test_a_pull_request_runs_the_spark_runtime_tests_a_path_of_their_own_reaches(self) -> None:
        """Root ADR-0580 revision 2026-12-03: S #1854 first failed a Spark test in the merge group (an hour
        and a queue cycle). Its own inputs run it on the pull request; a run-all path alone does not."""
        spark = "platforms/foundation-platform/infra/lakehouse/spark/jobs/gold_rebuild.py"

        def on_pull_request(paths: list[str]) -> set[str]:
            return scope.selected_gates(event_name="pull_request", base="a" * 40, head="b" * 40, paths=paths)

        self.assertEqual(on_pull_request([spark]), {"spark-runtime"})
        self.assertEqual(on_pull_request([spark, "Cargo.lock"]), {"spark-runtime"})
        self.assertEqual(on_pull_request(["Cargo.lock"]), set())
        self.assertEqual(on_pull_request([".github/workflows/foundation-ci.yml"]), set())
        self.assertEqual(
            scope.deferred_gates("pull_request", {"spark-runtime", "dagster-observe"}, None),
            {"spark-runtime", "dagster-observe"},
            "unknown paths leave every gate to the merge queue",
        )
        self.assertEqual(scope.deferred_gates("merge_group", set(scope.GATES), [spark]), set())

    def run_selector(self, event_name: str, paths: set[str]) -> tuple[str, str]:
        with tempfile.TemporaryDirectory() as temporary:
            github_env = Path(temporary) / "env"
            with mock.patch.object(scope, "git_changed_paths", return_value=paths), \
                    redirect_stdout(io.StringIO()) as out:
                scope.main([
                    "--gate", "boundary-slice", "--event-name", event_name,
                    "--base", "a" * 40, "--head", "b" * 40, "--github-env", str(github_env),
                ])
            return out.getvalue(), github_env.read_text(encoding="utf-8")

    def test_a_deferred_slice_warns_on_the_pull_request_and_only_then(self) -> None:
        boundary = {"scripts/tiles/boundary-slice-proof.sh"}
        out, env = self.run_selector("pull_request", boundary)
        self.assertIn("::warning title=boundary-slice deferred to the merge queue::", out)
        self.assertIn("FOUNDATION_CI_GATE_SELECTED=false", env)
        self.assertIn('"deferred_to_merge_queue": ["boundary-slice"]', out)

        out, env = self.run_selector("merge_group", boundary)
        self.assertNotIn("::warning", out)
        self.assertIn("FOUNDATION_CI_GATE_SELECTED=true", env)

        # Inputs unaffected: nothing was deferred, so there is nothing to warn about.
        out, env = self.run_selector("pull_request", {"products/gongzzang/README.md"})
        self.assertNotIn("::warning", out)
        self.assertIn('"deferred_to_merge_queue": []', out)

    def test_jobs_with_no_work_are_skipped_before_they_take_a_runner(self) -> None:
        """Root ADR-0324, from #907: one crate in foundation-outbox. The unselected gates, the
        suites and supply-chain took a runner each to find they had nothing to do."""
        crate = "platforms/foundation-platform/crates/foundation-outbox/src/r2.rs"
        selected = scope.selected_gates(event_name="pull_request", base="a" * 40, head="b" * 40, paths=[crate])
        skipped = scope.skipped_jobs(
            selected=selected,
            paths=[crate],
            crates_answer="some\t1 crate(s) changed\nchanged\tfoundation-outbox\naffected\tfoundation-outbox\n",
            suites_answer="some\tno suite reads it\n", event_name="pull_request")
        # A pull request keeps the Rust job and leaves the rest to the merge queue (root ADR-0580):
        # every gate, the Postgres integration job and the release dry run.
        self.assertEqual(
            skipped,
            ["aws-images", "boundary-slice", "compose-smoke", "dagster-observe", "kafka-integration",
             "postgres-integration", "release-image", "spark-runtime", "static-release-toolchain-windows", "suites",
             "supply-chain"],
        )
        self.assertNotIn("rust-quality", skipped)
        # The merge group runs what the same change reaches: the Kafka gate and Postgres integration.
        in_queue = scope.skipped_jobs(
            selected=scope.selected_gates(event_name="merge_group", base="a" * 40, head="b" * 40, paths=[crate]),
            paths=[crate],
            crates_answer="some\t1 crate(s) changed\nchanged\tfoundation-outbox\naffected\tfoundation-outbox\n",
            suites_answer="some\tno suite reads it\n", event_name="merge_group",
        )
        self.assertNotIn("kafka-integration", in_queue)
        self.assertNotIn("postgres-integration", in_queue)
        # And the pull request is told which jobs it left there.
        self.assertEqual(
            scope.left_to_the_queue(
                paths=[crate],
                crates_answer="some\t1 crate(s) changed\nchanged\tfoundation-outbox\naffected\tfoundation-outbox\n",
                suites_answer="some\tno suite reads it\n",
            ),
            ["postgres-integration"],
        )
        self.assertEqual(
            scope.left_to_the_queue(paths=["platforms/foundation-platform/README.md"],
                                    crates_answer="some\t0 crate(s) changed\n", suites_answer="some\tnone\n"),
            [],
        )
        queued = scope.skipped_jobs(
            selected=selected, paths=[crate],
            crates_answer="some\t1 crate(s) changed\nchanged\tfoundation-outbox\naffected\tfoundation-outbox\n",
            suites_answer="some\tno suite reads it\n", event_name="merge_group",
        )
        # Root ADR-0580 revision 2026-11-25: the merge group no longer runs the release dry run.
        self.assertIn("release-image", queued)
        # A document: no crate, so neither Rust job runs.
        doc = scope.skipped_jobs(
            selected=set(), paths=["platforms/foundation-platform/README.md"],
            crates_answer="some\t0 crate(s) changed\n", suites_answer="some\tnone\n", event_name="pull_request")
        self.assertIn("rust-quality", doc)
        self.assertIn("postgres-integration", doc)

    def test_the_release_dry_run_runs_only_when_started_by_hand(self) -> None:
        """Root ADR-0345, from 2026-10-29 (#939): the release workflow's own scope decides, and root
        ADR-0580 revision 2026-11-25: only a run started by hand (workflow_dispatch) asks it."""
        crate = "platforms/foundation-platform/crates/publisher/foundation-publisher-core/src/schema_registry.rs"
        self.assertTrue(scope.release_image_selected("workflow_dispatch", [crate]))
        self.assertTrue(scope.release_image_selected("workflow_dispatch", ["tools/release-build.contract.json"]))
        self.assertTrue(scope.release_image_selected("workflow_dispatch", None), "unknown paths build")
        self.assertTrue(scope.release_image_selected("workflow_dispatch", []))
        # The merge queue no longer waits on it (its longest job, up to 49 minutes of a 50-minute run on
        # 2026-11-24); a pull request never ran it; main and the nightly run leave it to the release
        # workflow, which builds main for real.
        for event in ("merge_group", "pull_request", "push", "schedule"):
            with self.subTest(event=event):
                self.assertFalse(scope.release_image_selected(event, [crate]))
                self.assertFalse(scope.release_image_selected(event, None))
        web = scope.skipped_jobs(selected=set(), paths=["products/gongzzang/apps/web/page.tsx"],
                                 crates_answer="", suites_answer="", event_name="pull_request")
        self.assertIn(scope.RELEASE_JOB, web)

    def test_an_unreadable_or_full_answer_skips_none_of_its_jobs(self) -> None:
        for crates, suites in (("", ""), ("all\tpush verifies every crate\n", "all\tx\n")):
            with self.subTest(crates=crates):
                skipped = scope.skipped_jobs(
                    selected=set(scope.GATES), paths=["x/y.md"], crates_answer=crates, suites_answer=suites,
                    event_name="merge_group",
                )
                # The merge group runs no release dry run and no AWS images check run, whatever the crate answer
                # (root ADR-0580 revision 2026-11-25; the AWS images' check run is a pull request's).
                self.assertEqual(skipped, [scope.AWS_IMAGES_JOB, scope.RELEASE_JOB])
                # On a pull request the same answer still leaves Postgres integration to the queue; x/y.md reaches
                # no AWS image.
                self.assertEqual(
                    scope.skipped_jobs(selected=set(scope.GATES), paths=["x/y.md"], crates_answer=crates,
                                       suites_answer=suites, event_name="pull_request"),
                    [scope.AWS_IMAGES_JOB, "postgres-integration", scope.RELEASE_JOB],
                )
        # Unknown paths (no comparison): supply-chain runs.
        self.assertNotIn(
            "supply-chain",
            scope.skipped_jobs(selected=set(), paths=None, crates_answer="some\tx\n", suites_answer="some\tx\n", event_name="pull_request"),
        )

    def test_a_manifest_or_policy_change_runs_supply_chain(self) -> None:
        for path in (
            "platforms/foundation-platform/crates/catalog/catalog-domain/Cargo.toml",
            "platforms/foundation-platform/deny.toml",
            "tools/cargo-deny.env",
            "tools/syft.env",
            "platforms/foundation-platform/Cargo.lock",
        ):
            with self.subTest(path=path):
                self.assertTrue(scope.supply_chain_selected([path], crates_all=False))
        self.assertFalse(scope.supply_chain_selected(["products/gongzzang/Cargo.toml"], crates_all=False))

    def test_skipped_jobs_writes_an_empty_list_for_an_untouched_area(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            output = Path(temporary) / "out"
            with redirect_stdout(io.StringIO()):
                scope.main(["--skipped-jobs", "--affected", "false", "--event-name", "pull_request",
                            "--github-output", str(output)])
            self.assertEqual(output.read_text(encoding="utf-8"), "skipped=[]\n")

    def test_the_scope_job_tells_a_pull_request_what_it_left_to_the_merge_queue(self) -> None:
        """Root ADR-0580: the gate jobs do not start on a pull request, so their own warning never
        prints there. The scope job names every job the merge group will run for this change."""
        crate = "platforms/foundation-platform/crates/foundation-outbox/src/kafka_broadcaster.rs"
        answer = "some\t1 crate(s) changed\nchanged\tfoundation-outbox\naffected\tfoundation-outbox\n"

        def run(event_name: str, paths: set[str] | None, failing: bool = False) -> tuple[str, list[str]]:
            changed = mock.Mock(side_effect=OSError("no git")) if failing else mock.Mock(return_value=paths)
            with tempfile.TemporaryDirectory() as temporary:
                output = Path(temporary) / "out"
                with mock.patch.object(scope, "git_changed_paths", changed), \
                        mock.patch.object(scope, "_selector", return_value=answer), \
                        redirect_stdout(io.StringIO()) as out:
                    scope.main(["--skipped-jobs", "--affected", "true", "--event-name", event_name,
                                "--base", "a" * 40, "--head", "b" * 40, "--github-output", str(output)])
                return out.getvalue(), json.loads(output.read_text(encoding="utf-8").removeprefix("skipped="))

        out, skipped = run("pull_request", {crate})
        for job in ("kafka-integration", "postgres-integration"):
            with self.subTest(job=job):
                self.assertIn(f"::warning title={job} deferred to the merge queue::", out)
                self.assertIn(job, skipped)
        self.assertNotIn("rust-quality", skipped)
        self.assertNotIn("title=spark-runtime", out, "a gate the change does not reach is not announced")
        # Root ADR-0580 revision 2026-11-25: the merge group runs no release dry run, so none is announced.
        self.assertNotIn("title=release-image", out)

        out, skipped = run("merge_group", {crate})
        self.assertNotIn("::warning", out)
        self.assertNotIn("kafka-integration", skipped)
        self.assertNotIn("postgres-integration", skipped)

        # No comparison: every gate counts as selected, and a pull request still leaves them all.
        out, skipped = run("pull_request", None, failing=True)
        for gate in scope.GATES:
            with self.subTest(gate=gate):
                self.assertIn(gate, skipped)
                self.assertIn(f"::warning title={gate} deferred to the merge queue::", out)
        out, skipped = run("merge_group", None, failing=True)
        self.assertEqual([gate for gate in scope.GATES if gate in skipped], [])

    def test_removing_a_required_route_is_detected(self) -> None:
        mutations = (
            ("boundary-slice", "prefixes", "scripts/tiles/"),
            (
                "boundary-slice",
                "prefixes",
                "platforms/foundation-platform/crates/foundation-outbox/",
            ),
            (
                "kafka-integration",
                "exact",
                "platforms/foundation-platform/docker/kafka-live.compose.yml",
            ),
            (
                "compose-smoke",
                "prefixes",
                "platforms/foundation-platform/infra/compose/",
            ),
            (
                "compose-smoke",
                "exact",
                "platforms/foundation-platform/.dockerignore",
            ),
            (
                "spark-runtime",
                "exact",
                "platforms/foundation-platform/compose.lakehouse.yml",
            ),
            (
                "spark-runtime",
                "exact",
                "scripts/verify/foundation-spark-runtime.sh",
            ),
            (
                "static-release-toolchain-windows",
                "exact",
                "platforms/foundation-platform/config/static-release-toolchain.contract.json",
            ),
            (
                "dagster-observe",
                "prefixes",
                "platforms/foundation-platform/orchestration/dagster/",
            ),
            (
                "dagster-observe",
                "exact",
                "platforms/foundation-platform/orchestration/jobs.v1.json",
            ),
        )
        for gate, kind, route in mutations:
            rules = copy.deepcopy(scope.RULES)
            rules[gate][kind].remove(route)
            with self.subTest(gate=gate), self.assertRaisesRegex(
                ValueError, "required witness is not covered"
            ):
                scope.validate_rules(rules)

    def test_git_diff_reports_both_sides_of_a_rename(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            repository = Path(directory)
            subprocess.run(["git", "init", "-q", repository], check=True)
            subprocess.run(
                ["git", "-C", repository, "config", "user.email", "ci@example.test"],
                check=True,
            )
            subprocess.run(
                ["git", "-C", repository, "config", "user.name", "CI test"], check=True
            )
            old_path = repository / "scripts" / "tiles" / "proof.sh"
            old_path.parent.mkdir(parents=True)
            old_path.write_text("old\n", encoding="utf-8")
            subprocess.run(["git", "-C", repository, "add", "scripts/tiles/proof.sh"], check=True)
            subprocess.run(["git", "-C", repository, "commit", "-qm", "old"], check=True)
            base = subprocess.run(
                ["git", "-C", repository, "rev-parse", "HEAD"],
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()
            new_path = repository / "docs" / "proof.sh"
            new_path.parent.mkdir()
            old_path.rename(new_path)
            subprocess.run(["git", "-C", repository, "add", "scripts/tiles/proof.sh", "docs/proof.sh"], check=True)
            subprocess.run(["git", "-C", repository, "commit", "-qm", "rename"], check=True)
            head = subprocess.run(
                ["git", "-C", repository, "rev-parse", "HEAD"],
                check=True,
                capture_output=True,
                text=True,
            ).stdout.strip()

            self.assertEqual(
                scope.git_changed_paths(repository, base, head),
                {"scripts/tiles/proof.sh", "docs/proof.sh"},
            )


    def test_a_change_main_made_after_the_branch_point_is_not_this_change(self) -> None:
        """#700 changed a publisher crate; main had since changed a workflow. Comparing the two
        trees counted main's workflow as the pull request's and ran every gate."""
        with tempfile.TemporaryDirectory() as directory:
            repository = Path(directory)

            def git(*args: str) -> str:
                return subprocess.run(
                    ["git", "-C", str(repository), *args], check=True, capture_output=True, text=True
                ).stdout.strip()

            def commit(path: str, message: str) -> str:
                target = repository / path
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text(message + "\n", encoding="utf-8")
                git("add", path)
                git("commit", "-qm", message)
                return git("rev-parse", "HEAD")

            subprocess.run(["git", "init", "-q", "-b", "main", str(repository)], check=True)
            git("config", "user.email", "ci@example.test")
            git("config", "user.name", "CI test")
            fork = commit("README.md", "start")
            base = commit(".github/workflows/foundation-ci.yml", "main moves a workflow")
            git("checkout", "-q", "-b", "change", fork)
            crate = "platforms/foundation-platform/crates/publisher/foundation-publisher-by-pnu/src/lib.rs"
            spark = "platforms/foundation-platform/infra/lakehouse/spark/jobs/gold_rebuild.py"
            head = commit(crate, "a publisher crate")

            self.assertEqual(scope.git_changed_paths(repository, base, head), {crate})
            selected = scope.path_selected_gates(
                event_name="pull_request", base=base, head=head, repository=repository
            )
            self.assertNotIn("spark-runtime", selected)
            self.assertNotIn("kafka-integration", selected)

            # A change that must select the Spark gate still does.
            head = commit(spark, "a Spark job")
            selected = scope.path_selected_gates(
                event_name="pull_request", base=base, head=head, repository=repository
            )
            self.assertIn("spark-runtime", selected)


class FoundationWorkflowScopeContractTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.workflow = FOUNDATION_WORKFLOW.read_text(encoding="utf-8")

    def test_required_foundation_aggregates_the_scope_and_twelve_jobs(self) -> None:
        self.assertIn(
            "needs: [scope, rust-quality, suites, static-release-toolchain-windows, supply-chain, "
            "postgres-integration, kafka-integration, compose-smoke, boundary-slice, spark-runtime, release-image, "
            "aws-images, dagster-observe]",
            self.workflow,
        )
        # The twelve jobs and the area scope job (root ADR-0313, ADR-0345, ADR-0333 stage 0, the AWS images' check run).
        self.assertEqual(self.workflow.count("REQUIRED_RESULT_"), 13)
        # Root ADR-0324: the scope job names the jobs with no work; each gate and the result read it.
        self.assertIn("--skipped-jobs", self._job_section("scope"))
        self.assertIn("CHANGE_SCOPE_SKIPPED: ${{ needs.scope.outputs.skipped }}", self.workflow)
        jobs = ("rust-quality", "suites", "supply-chain", "postgres-integration", scope.RELEASE_JOB, scope.AWS_IMAGES_JOB,
                *scope.GATES)
        for job in jobs:
            with self.subTest(job=job):
                self.assertIn(f"!contains(fromJSON(needs.scope.outputs.skipped), '{job}')", self._job_section(job))
        self.assertEqual(set(jobs) - set(scope.GATES),
                         {*scope.CRATE_JOBS, scope.SUITE_JOB, scope.SUPPLY_CHAIN_JOB, scope.RELEASE_JOB, scope.AWS_IMAGES_JOB})

    def test_the_aws_images_check_run_holds_no_write_and_publishes_nothing(self) -> None:
        # 2026-12-02: release 092c53bf's maintenance check failed on main, where the AWS image checks ran alone. A pull
        # request that reaches those images runs the same build and checks from main's cache, writing nothing.
        section = self._job_section(scope.AWS_IMAGES_JOB)
        self.assertIn("scripts/deploy/aws-images-build.py --check-only", section)
        self.assertIn("runs-on: ubuntu-24.04-arm", section)
        work = "\n".join(line for line in section.splitlines() if "name:" not in line)
        for forbidden in ("permissions:", "attest", "--publish-record", "docker login", "upload-artifact", "secrets."):
            with self.subTest(forbidden=forbidden):
                self.assertNotIn(forbidden, work)

    def test_the_aws_images_run_on_a_pull_request_that_reaches_them_and_never_in_the_queue(self) -> None:
        maintenance = "platforms/foundation-platform/orchestration/dagster/Dockerfile.maintenance"
        document = "platforms/foundation-platform/README.md"
        self.assertTrue(scope.aws_images_selected("pull_request", [maintenance]))
        self.assertTrue(scope.aws_images_selected("pull_request", ["scripts/deploy/aws-images-build.py"]))
        self.assertTrue(scope.aws_images_selected("workflow_dispatch", None))
        self.assertFalse(scope.aws_images_selected("pull_request", [document]))
        for event in ("merge_group", "push", "schedule"):
            with self.subTest(event=event):
                self.assertFalse(scope.aws_images_selected(event, [maintenance]))

    def test_the_release_dry_run_holds_no_write_and_publishes_nothing(self) -> None:
        # Root ADR-0345: the pull request's build reads main's cache and writes nothing anywhere.
        section = self._job_section(scope.RELEASE_JOB)
        self.assertIn("scripts/deploy/foundation-release-build.py", section)
        self.assertIn("--cache-read-only", section)
        work = "\n".join(line for line in section.splitlines() if "name:" not in line)
        for forbidden in ("permissions:", "attest", "release-push", "docker login", "upload-artifact", "secrets."):
            with self.subTest(forbidden=forbidden):
                self.assertNotIn(forbidden, work)

    def test_only_a_job_that_runs_pnpm_caches_pnpm(self) -> None:
        self.assertEqual(pnpm_caches_without_pnpm(self.workflow), [])
        self.assertIn("- name: Restore pnpm store", self._job_section("suites"))
        cached_only = (
            "name: x\njobs:\n  quiet:\n    steps:\n      - uses: actions/setup-node@x\n"
            "        with:\n          cache: pnpm\n      - run: cargo xtask verify foundation --part cargo\n"
            "  busy:\n    steps:\n      - uses: actions/setup-node@x\n        with:\n          cache: pnpm\n"
            "      - run: cargo xtask verify foundation --part suites\n"
        )
        self.assertEqual(pnpm_caches_without_pnpm(cached_only), ["quiet"])

    def test_each_heavy_job_uses_the_scope_selector_and_success_guard(self) -> None:
        for gate in scope.GATES:
            with self.subTest(gate=gate):
                section = self._job_section(gate)
                self.assertIn("scripts/ci/foundation_ci_scope.py", section)
                self.assertIn(f"--gate {gate}", section)
                self._assert_all_post_selector_steps_are_guarded(gate, section)

    def test_unguarded_post_selector_step_is_rejected(self) -> None:
        gate = "compose-smoke"
        section = self._job_section(gate)
        guard = 'if [ "${FOUNDATION_CI_GATE_SELECTED:-false}" != true ]; then'
        mutated = section.replace(guard, "if false; then", 1)
        self.assertNotEqual(section, mutated)
        with self.assertRaises(AssertionError):
            self._assert_all_post_selector_steps_are_guarded(gate, mutated)

    def test_post_selector_action_step_is_rejected(self) -> None:
        gate = "compose-smoke"
        section = self._job_section(gate)
        mutated = section + "      - uses: example/action@" + "1" * 40 + "\n"
        with self.assertRaises(AssertionError):
            self._assert_all_post_selector_steps_are_guarded(gate, mutated)

    def test_work_before_the_guard_is_rejected(self) -> None:
        gate = "compose-smoke"
        section = self._job_section(gate)
        guard = 'if [ "${FOUNDATION_CI_GATE_SELECTED:-false}" != true ]; then'
        mutated = section.replace(guard, f"echo UNGUARDED_WORK\n          {guard}", 1)
        self.assertNotEqual(section, mutated)
        with self.assertRaises(AssertionError):
            self._assert_all_post_selector_steps_are_guarded(gate, mutated)

    def test_step_condition_is_admitted_only_on_the_shared_rust_setup(self) -> None:
        gate = "kafka-integration"
        section = self._job_section(gate)
        gate_if = "        if: ${{ env.FOUNDATION_CI_GATE_SELECTED == 'true' }}\n"
        for mutated in (
            section.replace("      - name: Rust cache\n", "      - name: Restore anything\n", 1),
            section.replace(f"      - name: Set up Rust\n{gate_if}", "      - name: Set up Rust\n        if: always()\n", 1),
        ):
            self.assertNotEqual(section, mutated)
            with self.assertRaises(AssertionError):
                self._assert_all_post_selector_steps_are_guarded(gate, mutated)

    def _job_section(self, gate: str) -> str:
        start = self.workflow.index(f"  {gate}:\n")
        following = re.search(r"(?m)^  [a-z0-9-]+:\s*$", self.workflow[start + 3 :])
        end = start + 3 + following.start() if following else None
        return self.workflow[start:end]

    def _assert_all_post_selector_steps_are_guarded(
        self, gate: str, section: str
    ) -> None:
        steps = re.split(r"(?m)(?=^      - )", section)
        selector = next(
            index
            for index, step in enumerate(steps)
            if "scripts/ci/foundation_ci_scope.py" in step
        )
        for step in steps[selector + 1 :]:
            if not step.strip():
                continue
            # The shared Rust setup and its cache (root ADR-0155), and the apt package cache,
            # carry the gate as a step condition instead: a cache is an action, so it cannot open
            # with a shell guard, and an unselected run must neither restore nor save it.
            if "FOUNDATION_CI_GATE_SELECTED == 'true'" in step:
                self.assertRegex(
                    step,
                    r"(?m)^      - name: (Set up Rust|Rust cache|Restore apt package cache|Restore Spark packages)\n"
                    r"        if: \$\{\{ env\.FOUNDATION_CI_GATE_SELECTED == 'true' \}\}\n",
                    "only the shared Rust setup and the caches may skip by step condition",
                )
                continue
            # Its save is asked for only by scripts/ci/apt-install.sh, which runs only behind the
            # gate's shell guard, so an unselected run never sets PERFECTORY_APT_CACHE_SAVE.
            if re.search(r"(?m)^      - name: Save apt package cache\n", step):
                self.assertIn("env.PERFECTORY_APT_CACHE_SAVE != ''", step)
                continue
            # The Spark packages' save likewise: only scripts/ci/spark-packages.sh asks for it.
            if re.search(r"(?m)^      - name: Save Spark packages\n", step):
                self.assertIn("env.PERFECTORY_SPARK_PACKAGES_SAVE != ''", step)
                continue
            self.assertNotRegex(
                step,
                r"(?m)^(?:      - |        )uses:",
                "post-selector action steps cannot be bypassed by the gate guard",
            )
            if not re.search(r"(?m)^        run:", step):
                continue
            guard = (
                'if ($env:FOUNDATION_CI_GATE_SELECTED -ne "true") {'
                if gate == "static-release-toolchain-windows"
                else 'if [ "${FOUNDATION_CI_GATE_SELECTED:-false}" != true ]; then'
            )
            run_body = step.split("        run:", 1)[1]
            commands = [
                line.strip()
                for line in run_body.splitlines()[1:]
                if line.strip() and not line.strip().startswith("#")
            ]
            self.assertTrue(commands, "post-selector run step must have a command")
            self.assertEqual(
                commands[0],
                guard,
                "the unaffected guard must be the first executable statement",
            )
            self.assertIn(
                guard,
                step,
                "every run step after the selector must guard unaffected inputs",
            )
            self.assertRegex(
                step,
                rf"(?s){re.escape(guard)}.*?exit 0",
                "the unaffected guard must terminate the step successfully",
            )


if __name__ == "__main__":
    unittest.main()
