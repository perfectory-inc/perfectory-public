"""The black-box probe of the live by-PNU edges (scripts/ops/by-pnu-edge-probe.py).

A local HTTP server plays the edge: each path answers a list of responses in turn, the last repeated.
2026-10-29 is the case it was built for: every onbid photo GET after the first answered 500.
PNUs sit in the reserved synthetic region 99999; hashes are of the fixture's own bytes.
"""

import contextlib
import gzip
import hashlib
import http.server
import importlib.util
import io
import json
import os
import pathlib
import tempfile
import threading
import unittest
from unittest import mock

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("by_pnu_edge_probe", PLATFORM / "scripts/ops/by-pnu-edge-probe.py")
probe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(probe)

CONTRACT = probe.load(probe.CONTRACT)
PARCEL = CONTRACT["parcel_by_pnu_gateway"]
JSON_TYPE = PARCEL["content_type"]
POLICY = CONTRACT["by_pnu_section_packs"]["edge_probe"]
MEDIA_LANE = POLICY["media"]["documents_lane"]
OUTAGE = CONTRACT["by_pnu_section_packs"]["read_path"]["outage_header"]
PNU_GONE, PNU = "9999900000100000000", "9999900000200000000"
PHOTO = b"\xff\xd8\xff synthetic photo"
SHA = hashlib.sha256(PHOTO).hexdigest()
BLOB = f"/media/display/sha256/{SHA}.jpg"


def document(value):
    return 200, {"Content-Type": JSON_TYPE, "Content-Encoding": "gzip"}, gzip.compress(json.dumps(value).encode())


DOCUMENT = document({"pnu": PNU})
WITH_PHOTO = document({"pnu": PNU, "public_auction": {"rounds": [{"photos": [{"sha256": SHA, "media_format": "jpg"}]}]}})
PHOTO_ANSWER = (200, {"Content-Type": "image/jpeg"}, PHOTO)
SERVER_ERROR = (500, {"Content-Type": "text/plain"}, b"")
# The connection closed with no answer, as a read that times out gets none.
NO_ANSWER = None


def prefix(lane):
    return next(p for name, p, _ in probe.served_lanes(CONTRACT, "parcel") if name == lane)


class Edge(http.server.BaseHTTPRequestHandler):
    routes: dict = {}
    seen: list = []

    def do_GET(self):  # noqa: N802 - the http.server name
        Edge.seen.append((self.path, self.headers.get("User-Agent")))
        answers = Edge.routes.get(self.path, [(404, {}, b"")])
        answer = answers.pop(0) if len(answers) > 1 else answers[0]
        if answer is NO_ANSWER:
            self.close_connection = True
            return
        status, headers, body = answer
        self.send_response(status)
        for name, value in headers.items():
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


class EdgeFixture(unittest.TestCase):
    """A local edge, two lanes' gate samples, and the probe run against them."""

    def setUp(self):
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Edge)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.base = f"http://127.0.0.1:{server.server_address[1]}"
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.temp = pathlib.Path(temp.name)
        Edge.seen = []
        Edge.routes = {
            f"{prefix('parcel')}{PNU_GONE}": [(404, {}, b"")],
            f"{prefix('parcel')}{PNU}": [DOCUMENT],
            f"{prefix(MEDIA_LANE)}{PNU}": [WITH_PHOTO],
            BLOB: [PHOTO_ANSWER],
        }
        self.env = {probe.sample_variable("parcel"): self.sample("parcel", [PNU]),
                    probe.sample_variable(MEDIA_LANE): self.sample(MEDIA_LANE, [PNU_GONE, PNU])}

    def sample(self, lane, keys):
        path = self.temp / f"{lane}.json"
        path.write_text(json.dumps({"sample": keys}))
        return str(path)

    def run_probe(self, env=None):
        out, err = io.StringIO(), io.StringIO()
        with mock.patch.dict(os.environ, env if env is not None else self.env, clear=True), \
                contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            status = probe.main(["--base-url", self.base, "parcel"])
        self.output = out.getvalue() + err.getvalue()
        return status

    def reads(self, path):
        return sum(1 for seen, _ in Edge.seen if seen == path)


class TheProbe(EdgeFixture):
    def test_a_healthy_edge_passes_and_every_document_and_blob_is_read_twice(self):
        self.assertEqual(self.run_probe(), 0, self.output)
        self.assertEqual(self.reads(f"{prefix('parcel')}{PNU}"), 1 + POLICY["reads"])
        self.assertEqual(self.reads(BLOB), POLICY["reads"])
        self.assertIn("media", self.output)
        self.assertEqual({agent for _, agent in Edge.seen}, {POLICY["user_agent"]})

    def test_2026_10_29_a_blob_that_fails_on_its_cache_hit_fails_the_probe(self):
        Edge.routes[BLOB] = [PHOTO_ANSWER, SERVER_ERROR]
        self.assertEqual(self.run_probe(), 1)
        self.assertIn(f"GET {BLOB} (read 2 of 2) answered 500", self.output)

    def test_a_document_that_fails_on_its_second_read_fails_the_probe(self):
        Edge.routes[f"{prefix('parcel')}{PNU}"] = [DOCUMENT, DOCUMENT, SERVER_ERROR]
        self.assertEqual(self.run_probe(), 1)
        self.assertIn("(read 2 of 2) answered 500", self.output)

    def test_2026_11_10_a_gzip_encoded_blob_is_held_to_its_name_by_its_decoded_bytes(self):
        # CloudFront gzips a PDF for a client that accepts gzip; the PDF is whole, its encoding is not it.
        Edge.routes[BLOB] = [(200, {"Content-Type": "image/jpeg", "Content-Encoding": "gzip"}, gzip.compress(PHOTO))]
        self.assertEqual(self.run_probe(), 0, self.output)
        Edge.routes[BLOB] = [(200, {"Content-Type": "image/jpeg", "Content-Encoding": "gzip"}, gzip.compress(b"other"))]
        self.assertEqual(self.run_probe(), 1)
        self.assertIn(f"not the {SHA} in the name", self.output)

    def test_2026_11_11_a_read_with_no_answer_is_asked_again_and_an_answer_is_judged_at_once(self):
        path = f"{prefix('parcel')}{PNU}"
        # The scan's read, read 1, then read 2 gets no answer once: asked again, it passes.
        Edge.routes[path] = [DOCUMENT, DOCUMENT, NO_ANSWER, DOCUMENT]
        self.assertEqual(self.run_probe(), 0, self.output)
        self.assertEqual(self.reads(path), 1 + POLICY["reads"] + 1)
        self.assertIn("no answer", self.output)
        # No answer every time is a failure after transport_tries asks.
        Edge.seen = []
        Edge.routes[path] = [DOCUMENT, DOCUMENT, *[NO_ANSWER] * POLICY["transport_tries"], NO_ANSWER]
        self.assertEqual(self.run_probe(), 1)
        self.assertIn("(read 2 of 2) answered", self.output)
        self.assertIn(f"({POLICY['transport_tries']} tries)", self.output)
        # An answer, even a 500, is the edge's: never asked again.
        Edge.seen = []
        Edge.routes[path] = [DOCUMENT, DOCUMENT, SERVER_ERROR]
        self.assertEqual(self.run_probe(), 1)
        self.assertEqual(self.reads(path), 1 + POLICY["reads"])

    def test_a_blob_whose_bytes_do_not_hash_to_its_name_fails(self):
        Edge.routes[BLOB] = [(200, {"Content-Type": "image/jpeg"}, b"other bytes")]
        self.assertEqual(self.run_probe(), 1)
        self.assertIn(f"not the {SHA} in the name", self.output)

    def test_a_document_of_another_content_type_or_empty_fails(self):
        for answer in [(200, {"Content-Type": "text/html"}, b"<html>"), (200, {"Content-Type": JSON_TYPE}, b"")]:
            with self.subTest(answer[1]["Content-Type"]):
                Edge.routes[f"{prefix('parcel')}{PNU}"] = [answer]
                self.assertEqual(self.run_probe(), 1)

    def test_a_nearby_answer_whose_nearest_facilities_are_all_null_fails(self):
        lane = "parcel-nearby"
        fields = POLICY["content"][lane]["any_of"]
        path = f"{prefix(lane)}{PNU}"
        env = {**self.env, probe.sample_variable(lane): self.sample(lane, [PNU])}
        empty = {field: None for field in fields} | {"commercial_store_count": 42}
        Edge.routes[path] = [document({"pnu": PNU, "nearby": empty})]
        self.assertEqual(self.run_probe(env), 1)
        self.assertIn(f"GET {path} (read 1 of 2): every one of nearby.", self.output)
        # One nearest facility is enough: a parcel far from a railway is still a parcel.
        Edge.routes[path] = [document({"pnu": PNU, "nearby": empty | {"school": {"name": "학교", "distance_m": 420}}})]
        self.assertEqual(self.run_probe(env), 0, self.output)
        # A document with no section object fails too.
        Edge.routes[path] = [document({"pnu": PNU})]
        self.assertEqual(self.run_probe(env), 1)
        self.assertIn("no 'nearby' object", self.output)

    def test_a_lane_the_content_rule_does_not_name_is_held_to_a_non_empty_object_only(self):
        self.assertNotIn("parcel", POLICY["content"])
        self.assertEqual(self.run_probe(), 0, self.output)

    def test_an_ended_entry_is_passed_over_for_the_first_one_served(self):
        # The public auction sample's first PNU answers 404 (its auction ended): not a failure.
        self.assertEqual(self.run_probe(), 0, self.output)
        self.assertEqual(self.reads(f"{prefix(MEDIA_LANE)}{PNU_GONE}"), 2)

    def test_a_sample_none_of_whose_entries_is_served_fails(self):
        env = {**self.env, probe.sample_variable("parcel"): self.sample("parcel", [PNU_GONE])}
        self.assertEqual(self.run_probe(env), 1)
        self.assertIn("parcel: none of the first", self.output)

    def test_no_named_blob_skips_the_media_read_and_says_so(self):
        Edge.routes[f"{prefix(MEDIA_LANE)}{PNU}"] = [DOCUMENT]
        self.assertEqual(self.run_probe(), 0, self.output)
        self.assertEqual(self.reads(BLOB), 0)
        self.assertIn("names a blob; nothing to read", self.output)

    def test_2026_12_19_a_lane_without_a_sample_whose_manifest_the_worker_cannot_read_fails(self):
        # The 실거래 lane answered 503 to everyone for three days: it had no sample, so nothing asked it.
        lane = "parcel-real-transaction"
        path = f"{prefix(lane)}{probe.UNBAKED_PNU}"
        self.assertEqual(self.run_probe(), 0, self.output)
        self.assertEqual(self.reads(path), 1, "every lane the Worker serves is asked, sampled or not")
        Edge.routes[path] = [(503, {OUTAGE: "manifest-invalid"}, b"")]
        self.assertEqual(self.run_probe(), 1)
        self.assertIn(f"{lane}: GET {path} answered 503 (manifest-invalid)", self.output)
        # Never published: nothing to read yet.
        Edge.routes[path] = [(503, {OUTAGE: "manifest-absent"}, b"")]
        self.assertEqual(self.run_probe(), 0, self.output)

    def test_an_edge_none_of_whose_lanes_was_published_fails(self):
        for _lane, path, _ in probe.served_lanes(CONTRACT, "parcel"):
            Edge.routes[f"{path}{probe.UNBAKED_PNU}"] = [(503, {OUTAGE: "manifest-absent"}, b"")]
        self.assertEqual(self.run_probe({}), 1)
        self.assertIn("no lane was probed", self.output)

    def test_a_lane_keyed_by_a_suffix_is_asked_a_key_its_pattern_admits(self):
        lane = "unit-price"
        suffix = CONTRACT["by_pnu_lanes"][lane]["document_key_suffix"]["pattern"]
        asked = []
        with mock.patch.object(probe.Probe, "get", lambda one, path: asked.append(path) or (404, {}, b"")), \
                contextlib.redirect_stdout(io.StringIO()):
            probe.Probe(CONTRACT, self.base).unsampled(lane, "/p/")
        self.assertRegex(asked[0], f"^/p/{probe.UNBAKED_PNU}/(?:{suffix})$")


class TheContract(unittest.TestCase):
    def test_a_kind_lane_is_served_under_its_hosts_prefix_with_its_kind(self):
        lanes = {name: path for name, path, _ in probe.served_lanes(CONTRACT, "parcel")}
        self.assertEqual(lanes["parcel"], PARCEL["request_path"]["prefix"])
        kind = CONTRACT["by_pnu_lanes"][MEDIA_LANE]["kind"]
        self.assertEqual(lanes[MEDIA_LANE], PARCEL["request_path"]["prefix"].replace("/by-pnu/", f"/{kind}/by-pnu/"))
        self.assertEqual(CONTRACT["by_pnu_lanes"][MEDIA_LANE]["host"], "parcel_by_pnu_gateway")
        self.assertEqual(CONTRACT["parcel_media"]["lane"], "parcel")

    def test_a_sample_s_entry_is_requested_as_pnu_then_suffix(self):
        self.assertEqual(probe.request_path_of(PNU), PNU)
        path = f"{PNU}/00000000-0000-0000-0000-000000000000"
        self.assertEqual(probe.request_path_of(path), path)
        self.assertEqual(probe.request_path_of(path.replace("/", "")), path)

    def test_the_timer_probes_every_by_pnu_worker_on_its_production_hostname(self):
        workers = dict(probe.production_workers(CONTRACT))
        self.assertEqual(set(workers), {"parcel", "building", "unit-price"})
        self.assertEqual(workers["parcel"], PARCEL["public_hostname"])

    def test_the_media_key_follows_the_served_media_rule(self):
        keys = list(probe.media_keys(json.loads(gzip.decompress(WITH_PHOTO[2])), "media"))
        self.assertEqual(keys, [BLOB.lstrip("/")])
        self.assertRegex(keys[0], f"^(?:{CONTRACT['parcel_media']['path_pattern']})$")
        self.assertEqual(probe.load(probe.ONBID)["media"]["object_prefix"], "media")


class TheUnits(unittest.TestCase):
    def test_the_worker_deploy_runs_this_probe(self):
        deploy = (PLATFORM / "scripts/deploy/worker_autodeploy.py").read_text(encoding="utf-8")
        self.assertIn('"scripts/ops/by-pnu-edge-probe.py"', deploy)
        self.assertIn('script_module("by_pnu_edge_probe", "ops/by-pnu-edge-probe.py")', deploy)


if __name__ == "__main__":
    unittest.main()
