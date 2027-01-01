"""A window opened before a release still gets the files it asks for (contract gongzzang_app.kept_static): each release puts
its web's before an apply follows it, and the front asks the store first and the web after it, whose 404 no one keeps."""

from __future__ import annotations

import sys
import unittest
from pathlib import Path

import aws_stack
from aws_stack import PLATFORM, ROOT, body

sys.path.insert(0, str(ROOT / "scripts" / "deploy"))
import images  # noqa: E402

CDN = PLATFORM / "infra" / "cdn"


class EachReleasePutsItsWebsFiles(unittest.TestCase):
    def test_a_release_puts_them_whether_or_not_it_builds_the_web_and_stops_if_it_cannot(self) -> None:
        jobs = aws_stack.yaml_file(ROOT / ".github" / "workflows" / "release.yml")["jobs"]
        puts = {name: [step for step in job.get("steps", []) if step.get("run") == "python3 scripts/deploy/images.py static"] for name, job in jobs.items()}
        [there], [built] = puts["plan"], puts["images"]
        self.assertEqual(there["if"], "${{ !contains(steps.missing.outputs.jobs, '\"gongzzang-web\"') }}")
        self.assertEqual(built["if"], "${{ matrix.job == 'gongzzang-web' }}")
        self.assertIn("images.py build", jobs["images"]["steps"][jobs["images"]["steps"].index(built) - 1]["run"])
        self.assertIn(images.WEB, images.jobs())
        for job in ("plan", "images"):
            self.assertFalse([step for step in (jobs[job], *puts[job]) if "continue-on-error" in step])

    def test_they_are_the_one_layer_the_dockerfile_copies_them_in(self) -> None:
        self.assertIn(f"/.next/static {images.STATIC}\n", (ROOT / "products/gongzzang/apps/web/Dockerfile").read_text(encoding="utf-8"))
        history = [{"created_by": "base"}, {"created_by": "ENV PORT=3000", "empty_layer": True},
                   {"created_by": f"COPY /repo/.next/static {images.STATIC} # buildkit"}, {"created_by": "RUN printf"}]
        layers = [{"digest": digest} for digest in ("sha256:base", "sha256:static", "sha256:run")]
        self.assertEqual(images.static_layer({"history": history}, {"layers": layers}), "sha256:static")

    def test_every_file_is_written_anew_but_no_source_map(self) -> None:
        rest, *text = images.copies(Path("static"), "s3://store/_next/static/")
        self.assertEqual([rest[index + 1] for index, word in enumerate(rest) if word == "--exclude"], ["*.map", "*.js", "*.css"])
        self.assertNotIn("--include", rest)
        for command in text:
            self.assertEqual(command[command.index("--exclude"):][:3], ["--exclude", "*", "--include"])
        self.assertEqual({command[command.index("--include") + 1] for command in text}, {"*.js", "*.css"})
        for command in (rest, *text):
            # `sync` would leave an unchanged file its first day, and the lifecycle would take the running release's.
            self.assertEqual(command[:3], ["aws", "s3", "cp"])


class TheFrontAsksTheStoreThenTheWeb(unittest.TestCase):
    def setUp(self) -> None:
        self.front = body("aws_cloudfront_distribution.front", CDN)

    def test_whatever_the_store_refuses_the_web_answers(self) -> None:
        [group] = self.front["dynamic"]["origin_group"]
        content = group["content"][0] if isinstance(group["content"], list) else group["content"]
        members = [member["origin_id"] for member in content["member"]]
        self.assertEqual(members, ["${local.kept_static_store}", "${each.value.default_door}"])
        criteria = content["failover_criteria"]
        criteria = criteria[0] if isinstance(criteria, list) else criteria
        # A missing file, a store that lets the front read nothing, and a store that is down.
        self.assertEqual(criteria["status_codes"], [403, 404, 500, 502, 503, 504])

    def test_the_static_path_comes_before_the_web_s_own_and_is_the_store_s_prefix(self) -> None:
        local = aws_stack.stack(CDN)["locals"]
        self.assertIn('path = "/${kept.prefix}*", origin = "kept-static", cache = "origin"', str(local["behaviours"]).replace("\\", ""))
        self.assertEqual(aws_stack.contract()["gongzzang_app"]["kept_static"]["prefix"], "_next/static/")

    def test_no_cookie_and_no_sign_in_goes_with_the_question(self) -> None:
        kept = body("aws_cloudfront_cache_policy.kept", CDN)["parameters_in_cache_key_and_forwarded_to_origin"]
        kept = kept[0] if isinstance(kept, list) else kept
        visitor = body("aws_cloudfront_origin_request_policy.visitor", CDN)
        for cookies in (kept["cookies_config"], visitor["cookies_config"]):
            self.assertEqual((cookies[0] if isinstance(cookies, list) else cookies)["cookie_behavior"], "none")
        self.assertNotIn("Authorization", str(visitor) + str(kept))


if __name__ == "__main__":
    unittest.main()
