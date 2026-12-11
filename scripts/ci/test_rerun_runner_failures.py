#!/usr/bin/env python3
"""Only a run whose failed jobs reached no failed step, or failed only at an attestation the transparency log answered
with a 5xx, is re-run, once, outside the merge queue."""

from __future__ import annotations

import importlib.util
import pathlib
import unittest

spec = importlib.util.spec_from_file_location(
    "rerun_runner_failures", pathlib.Path(__file__).with_name("rerun_runner_failures.py")
)
rr = importlib.util.module_from_spec(spec)
spec.loader.exec_module(rr)


def job(conclusion: str, steps: list[str]) -> dict:
    return {"conclusion": conclusion, "steps": [{"conclusion": s} for s in steps]}


RUN = {"conclusion": "failure", "run_attempt": 1, "event": "pull_request"}


class RerunRunnerFailuresTest(unittest.TestCase):
    def test_a_job_that_failed_with_no_failed_step_is_re_run(self) -> None:
        self.assertTrue(rr.should_rerun(RUN, [job("failure", []), job("success", ["success"])]))

    def test_a_failed_step_is_a_real_failure(self) -> None:
        self.assertFalse(rr.should_rerun(RUN, [job("failure", ["success", "failure"])]))

    def test_one_real_failure_beside_a_runner_failure_is_not_re_run(self) -> None:
        self.assertFalse(rr.should_rerun(RUN, [job("failure", []), job("failure", ["failure"])]))

    def test_a_run_is_re_run_at_most_once(self) -> None:
        self.assertFalse(rr.should_rerun({**RUN, "run_attempt": 2}, [job("failure", [])]))

    def test_the_merge_queue_has_already_removed_the_entry(self) -> None:
        self.assertFalse(rr.should_rerun({**RUN, "event": "merge_group"}, [job("failure", [])]))

    def test_a_cancelled_or_green_run_is_left_alone(self) -> None:
        self.assertFalse(rr.should_rerun({**RUN, "conclusion": "cancelled"}, [job("failure", [])]))
        self.assertFalse(rr.should_rerun(RUN, [job("success", ["success"])]))


def attested(conclusion: str, *failed: str) -> dict:
    return {"id": 7, "conclusion": conclusion,
            "steps": [{"name": "Build", "conclusion": "success"}] + [{"name": n, "conclusion": "failure"} for n in failed]}


TLOG = "##[error]InternalError: error creating tlog entry - (500) unexpected result from transparency log"


class TransparencyLogFailuresTest(unittest.TestCase):
    # W136 2026-12-11: Rekor answered 500 to one attestation in a few; every main release build failed.
    def test_an_attestation_the_log_refused_is_re_run_once(self) -> None:
        jobs = [attested("failure", "Attest the AWS images"), job("success", ["success"])]
        self.assertEqual(rr.rerun_reason(RUN, jobs, lambda _: TLOG), "an attestation met a transparency log 5xx")
        self.assertIsNone(rr.rerun_reason({**RUN, "run_attempt": 2}, jobs, lambda _: TLOG))
        self.assertIsNone(rr.rerun_reason({**RUN, "event": "merge_group"}, jobs, lambda _: TLOG))

    def test_main_s_newest_build_is_re_run_while_the_log_refuses_and_no_newer_commit_supersedes_it(self) -> None:
        # Coordinator 2026-12-11: Rekor v1's storage limit outlasted one re-run; the bound is the commit, not a count.
        jobs = [attested("failure", "Attest the AWS images")]
        on_main = {**RUN, "head_branch": "main", "head_sha": "abc", "run_attempt": 3}
        self.assertEqual(rr.rerun_reason(on_main, jobs, lambda _: TLOG, "abc"), "an attestation met a transparency log 5xx")
        self.assertIsNone(rr.rerun_reason(on_main, jobs, lambda _: TLOG, "def"))
        self.assertIsNone(rr.rerun_reason(on_main, jobs, lambda _: TLOG))
        self.assertIsNone(rr.rerun_reason({**on_main, "head_branch": "feature"}, jobs, lambda _: TLOG, "abc"))
        self.assertIsNone(rr.rerun_reason(on_main, [job("failure", ["success"])], lambda _: TLOG, "abc"))

    def test_any_other_failure_is_left_alone(self) -> None:
        self.assertIsNone(rr.rerun_reason(RUN, [attested("failure", "Attest the AWS images")],
                                          lambda _: "##[error]Error: verification failed"))
        self.assertIsNone(rr.rerun_reason(RUN, [attested("failure", "Attest the AWS images")],
                                          lambda _: "error creating tlog entry - (400) bad request"))
        self.assertIsNone(rr.rerun_reason(RUN, [attested("failure", "Build the images")], lambda _: TLOG))
        self.assertIsNone(rr.rerun_reason(RUN, [attested("failure", "Attest the AWS images"),
                                                attested("failure", "Build the images")], lambda _: TLOG))

    def test_a_log_is_read_only_for_a_job_that_failed_at_an_attestation(self) -> None:
        read = []
        rr.rerun_reason(RUN, [attested("failure", "Build the images")], lambda job: read.append(job) or TLOG)
        self.assertEqual(read, [])


class JobLogTest(unittest.TestCase):
    # W136 2026-12-11 12:11Z: the log was not served yet when the release build's completion started the re-run.
    def test_a_log_not_served_yet_is_asked_again_and_then_left_for_the_next_look(self) -> None:
        from unittest import mock

        answers = iter([mock.Mock(returncode=1, stdout="", stderr="HTTP 404"), mock.Mock(returncode=0, stdout=TLOG, stderr="")])
        waits = []
        with mock.patch.object(rr.subprocess, "run", side_effect=lambda *a, **k: next(answers)):
            self.assertEqual(rr.job_log("o/r", {"id": 7}, wait=waits.append), TLOG)
        self.assertEqual(waits, [rr.LOG_WAIT_SECONDS])
        with mock.patch.object(rr.subprocess, "run", return_value=mock.Mock(returncode=1, stdout="", stderr="HTTP 404")):
            self.assertEqual(rr.job_log("o/r", {"id": 7}, wait=lambda _: None), "")


if __name__ == "__main__":
    unittest.main()
