"""What a front does before a request goes on (infra/cdn front.js): a deployment opens nothing a person closed, and our
services get every header they read and none but the named."""

from __future__ import annotations

import json
import pathlib
import re
import shutil
import subprocess
import unittest

from aws_stack import PLATFORM, ROOT, body, contract, stack

CDN = PLATFORM / "infra" / "cdn"
FRONTS = json.loads((PLATFORM / "config" / "cdn-front-door.contract.json").read_text(encoding="utf-8"))
HEADERS = FRONTS["load_balancer"]["headers"]


def named(path: pathlib.Path, pattern: str) -> str:
    [found] = re.findall(pattern, path.read_text(encoding="utf-8"))
    return found


class TheFrontFunction(unittest.TestCase):
    @unittest.skipUnless(shutil.which("node"), "node is not installed")
    def test_its_own_tests_pass(self) -> None:
        run = subprocess.run(["node", "--test", str(CDN / "front.test.mjs")], capture_output=True, encoding="utf-8", check=False)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)

    def test_what_was_closed_before_a_deployment_is_closed_after_it(self) -> None:
        resources = stack(CDN)["resource"]
        # The store's keys are in no stack, and the role that applies them may not write one.
        self.assertFalse([kind for kind in resources if kind.startswith("aws_cloudfrontkeyvaluestore")])
        policy = (PLATFORM / contract()["ci"]["cloudflare"]["apply_policy"]).read_text(encoding="utf-8")
        self.assertNotIn("cloudfront-keyvaluestore:", policy)
        store = body("aws_cloudfront_key_value_store.closed", CDN)
        self.assertEqual(store["name"], "${local.contract.closing.store}")
        [lifecycle] = store["lifecycle"] if isinstance(store["lifecycle"], list) else [store["lifecycle"]]
        self.assertIs(lifecycle["prevent_destroy"], True)
        self.assertNotIn("import_source", store)

    def test_every_path_of_a_service_and_of_the_web_passes_it(self) -> None:
        front = body("aws_cloudfront_distribution.front", CDN)
        text = json.dumps([front["default_cache_behavior"], front["dynamic"]["ordered_cache_behavior"]]).replace('\\"', '"')
        self.assertIn("aws_cloudfront_function.front[each.key].arn", text)
        self.assertIn('ordered_cache_behavior.value.cache == "balanced" ? [aws_cloudfront_function.front["${each.key}-balanced"].arn]', text)

    def test_it_closes_what_the_web_passes_on_where_the_web_passes_it_on(self) -> None:
        self.assertEqual(FRONTS["fronts"]["gongzzang"]["relay"], named(ROOT / "packages" / "platform" / "browser.ts", r'RELAY_BASE = "([^"]+)"'))

    def test_a_service_gets_every_header_its_document_and_the_edge_name(self) -> None:
        asked = {name for path in contract()["api_edge"]["apis"].values()
                 for operations in json.loads((PLATFORM / path).read_text(encoding="utf-8"))["paths"].values()
                 for operation in operations.values()
                 for name in [each["name"].lower() for each in operation.get("parameters", []) if each["in"] == "header"]}
        self.assertTrue(asked)
        edge = PLATFORM / "infra" / "identity-edge" / "api-edge.mjs"
        forwarded = json.loads(named(edge, r"FORWARDED_HEADERS = (\[[^\]]+\])"))
        self.assertLessEqual({*asked, *forwarded, named(edge, r'STAFF_ADDRESS_HEADER = "([^"]+)"')}, set(HEADERS))

    def test_an_answer_that_never_changes_says_so_in_the_document(self) -> None:
        """The front keeps the answers whose document names a Cache-Control (infra/doors `kept`), and asks for every other each time."""
        for source in PLATFORM.glob("services/*/src/**/*.rs"):
            if "tests" not in source.parts and source.name != "tests.rs" and (text := source.read_text(encoding="utf-8")).find('immutable"') >= 0:
                self.assertRegex(text, r'headers\(\s*\("Cache-Control"', source.as_posix())

    def test_a_kept_answer_is_asked_for_with_nothing_of_one_visitor(self) -> None:
        kept = body("aws_cloudfront_origin_request_policy.kept_service", CDN)
        [headers], [queries], [cookies] = kept["headers_config"], kept["query_strings_config"], kept["cookies_config"]
        self.assertEqual(headers["headers"][0]["items"], ["Host", "${local.r2.visitor_rate_limit.viewer_address_header}"])
        self.assertEqual((queries["query_string_behavior"], cookies["cookie_behavior"]), ("none", "none"))

    def test_a_visitor_cannot_ask_for_the_edition_that_comes_next(self) -> None:
        """Only the lane that switches the edition asks for it, inside the VPC."""
        platform = json.loads((PLATFORM / "jobs" / "platform.definition.json").read_text(encoding="utf-8"))

        def found(value):
            if isinstance(value, dict):
                yield from ([value["next_header"]] if "next_header" in value else [])
                for each in value.values():
                    yield from found(each)
        for name in [*found(platform)]:
            self.assertNotIn(name.lower(), HEADERS)
        self.assertEqual(HEADERS, [name.lower() for name in HEADERS])


if __name__ == "__main__":
    unittest.main()
