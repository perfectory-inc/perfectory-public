"""The API platform's edge Worker (contract api_edge; infra/identity-edge api-edge.tf).

The Worker serves the routes the fronted services' OpenAPI documents declare and reaches each service's hostname with
one Access service token. These tests run the Worker's own tests and keep every fronted service admitting that token.
"""

from __future__ import annotations

import fnmatch
import json
import pathlib
import re
import shutil
import subprocess
import tempfile
import unittest

from aws_stack import body

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
EDGE = PLATFORM / "infra" / "identity-edge"
CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))


class TheApiEdge(unittest.TestCase):
    @unittest.skipUnless(shutil.which("node"), "node is not installed")
    def test_the_workers_own_tests_pass(self) -> None:
        run = subprocess.run(["node", "--test", str(EDGE / "api-edge.test.mjs")], capture_output=True, encoding="utf-8",
                             check=False)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)

    @unittest.skipUnless(shutil.which("node"), "node is not installed")
    def test_the_route_table_is_written_into_the_module_and_the_module_still_parses(self) -> None:
        # A JSON binding holds at most 5 KB (cloudflare-apply 50759153608: ROUTES at 6.7 kB): the upload writes the
        # table over the module's one empty declaration instead, as api-edge.tf's content does.
        script = body("cloudflare_workers_script.api_edge", EDGE)
        self.assertNotIn("ROUTES", [binding.get("name") for binding in script["bindings"]])
        source = (EDGE / "api-edge.mjs").read_text(encoding="utf-8")
        tag = "const ROUTES = [];"
        self.assertEqual(source.count(tag), 1)
        # The upload is one module, so the one file it imports goes in the import's place (api-edge.tf api_edge_source).
        [line, shared] = re.search(r'^import .* from "(.+)";$', source, re.MULTILINE).group(0, 1)
        self.assertEqual(len(re.findall(r"^import ", source, re.MULTILINE)), 1)
        self.assertIn(json.dumps(line), (EDGE / "api-edge.tf").read_text(encoding="utf-8"))
        source = source.replace(line, (EDGE / shared).read_text(encoding="utf-8"))
        self.assertNotRegex(source, re.compile(r"^import ", re.MULTILINE))
        routes = [{"origin": CONTRACT[service]["hostname"], "pattern": f"^{route}$", "methods": ["GET"]}
                  for service, document in CONTRACT["api_edge"]["apis"].items()
                  for route in json.loads((PLATFORM / document).read_text(encoding="utf-8"))["paths"]]
        self.assertGreater(len(json.dumps(routes)), 5 * 1024)
        with tempfile.TemporaryDirectory() as directory:
            rendered = pathlib.Path(directory) / "api-edge.mjs"
            rendered.write_text(source.replace(tag, f"const ROUTES = {json.dumps(routes)};"), encoding="utf-8")
            run = subprocess.run(["node", "--check", str(rendered)], capture_output=True, encoding="utf-8", check=False)
        self.assertEqual(run.returncode, 0, run.stdout + run.stderr)

    def test_no_other_door_takes_a_path_the_edge_answers(self) -> None:
        # CloudFront asks the first door whose pattern takes the address, and the edge's is the one asked last.
        front = json.loads((PLATFORM / "config" / "cdn-front-door.contract.json").read_text(encoding="utf-8"))
        # A door on the edge's own origin asks the edge too, and only keeps the answers.
        edge = front["doors"][front["fronts"]["api"]["default_door"]]["origin_hostname"]
        taken = {pattern: name for name, door in front["doors"].items()
                 if door["front"] == "api" and door["origin_hostname"] != edge for pattern in door["paths"]}
        for document in CONTRACT["api_edge"]["apis"].values():
            for route in json.loads((PLATFORM / document).read_text(encoding="utf-8"))["paths"]:
                path = re.sub(r"\{[^}]+\}", "one", route)
                self.assertEqual([pattern for pattern in taken if fnmatch.fnmatchcase(path, pattern)], [], route)
        connections = json.loads((PLATFORM / "config" / "r2-connections.contract.json").read_text(encoding="utf-8"))
        edition = connections["serving_edition"]["request_path"]
        for path in ("/v1/parcels/by-pnu/one", "/v1/parcels/energy/by-pnu/_capabilities", edition):
            self.assertEqual({taken[pattern] for pattern in taken if fnmatch.fnmatchcase(path, pattern)}, {"catalog"}, path)

    def test_every_fronted_service_has_a_hostname_a_document_and_admits_the_edge(self) -> None:
        apis = CONTRACT["api_edge"]["apis"]
        self.assertTrue(apis)
        for service, document in apis.items():
            self.assertTrue(CONTRACT[service]["hostname"], service)
            paths = json.loads((PLATFORM / document).read_text(encoding="utf-8"))["paths"]
            self.assertTrue(paths, document)
            policies = body(f"cloudflare_zero_trust_access_application.{service}", EDGE)["policies"]
            self.assertIn("${cloudflare_zero_trust_access_policy.api_edge.id}", [p["id"] for p in policies], service)

    def test_each_published_document_says_where_its_routes_are_called(self) -> None:
        public = {PLATFORM / document for document in CONTRACT["api_edge"]["apis"].values()}
        for path in sorted((PLATFORM / "generated" / "openapi").glob("*.json")):
            servers = [server["url"] for server in json.loads(path.read_text(encoding="utf-8"))["servers"]]
            self.assertEqual(servers, [f"https://{CONTRACT['api_edge']['hostname']}" if path in public else "/"], path.name)


if __name__ == "__main__":
    unittest.main()
