"""A window opened before a release still gets the files it asks for (contract gongzzang_app.kept_static): they are copied
before the web moves, and the front asks the store first and the web after it, whose 404 no one keeps."""

from __future__ import annotations

import importlib.util
import unittest
from pathlib import Path

import aws_stack
from aws_stack import PLATFORM, ROOT, body

CDN = PLATFORM / "infra" / "cdn"
SCRIPT = ROOT / "scripts" / "deploy" / "keep-web-static.py"


def script():
    spec = importlib.util.spec_from_file_location("keep_web_static", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class TheFilesAreCopiedBeforeTheWebMoves(unittest.TestCase):
    def test_the_copy_is_the_step_before_the_platform_s_apply_and_stops_it(self) -> None:
        steps = aws_stack.yaml_file(ROOT / ".github" / "workflows" / "aws-apply.yml")["jobs"]["platform"]["steps"]
        [apply] = [index for index, step in enumerate(steps) if "aws-stack.py apply platform" in step.get("run", "")]
        copy = steps[apply - 1]
        self.assertEqual(copy["run"], 'python3 scripts/deploy/keep-web-static.py "$COMMIT"')
        self.assertEqual(copy["env"]["COMMIT"], steps[apply]["env"]["COMMIT"])
        self.assertFalse({"if", "continue-on-error"} & set(copy))

    def test_it_copies_the_image_s_static_files_and_no_source_map(self) -> None:
        module = script()
        dockerfile = (ROOT / "products/gongzzang/apps/web/Dockerfile").read_text(encoding="utf-8")
        self.assertIn(f"/.next/static {module.SOURCE}\n", dockerfile)
        rest, *text = module.copies(Path("static"), "s3://store/_next/static/")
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
