"""The credential vendor serves a lane its own objects and nothing else (object half).

infra/aws/r2-vend (vend.py, r2_credentials.py) with Cloudflare and Secrets Manager replaced, and what each credential
was signed for read back out of it: the lane is the
alias the call came through; `credentials` are read-write on the lane's write prefixes and read-only on its read
prefixes only, with an expiration from the one platform lifetime; an empty scope is refused, never widened; a lane
naming tables and the `pin` call are refused (the table half waits); before the owner places the
token it is inert; every call logs the lane, the run and the expiry, never a value.
"""

import base64
import contextlib
import datetime
import hashlib
import hmac
import io
import json
import os
import pathlib
import sys
import types
import unittest
import unittest.mock

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "infra" / "aws" / "r2-vend"))
import r2_credentials  # noqa: E402
import vend  # noqa: E402

BUCKET = "foundation-platform-lakehouse-prod"
ACCOUNT = "synthetic-account"
LANES = {"writes": {"write_prefixes": ["bronze/source=a__list/", "onbid/media/", "collector-state/writes/"],
                    "read_prefixes": []},
         "reads_too": {"write_prefixes": ["bronze/source=b__x/"], "read_prefixes": ["bronze/source=c__profile/"]},
         "reads_only": {"write_prefixes": [], "read_prefixes": ["control/by-pnu-gate-sample/"]},
         "no_scope": {"write_prefixes": [], "read_prefixes": []},
         "tables": {"write_prefixes": ["bronze/source=d__x/"], "read_tables": ["silver.t"]},
         "tiles": {"write_prefixes": ["collector-state/tiles/"], "read_prefixes": [],
                   "tile_prefixes": ["gold/vector-tiles/releases/parcels-", "tiles/parcels/"]},
         "tile_lists": {"write_prefixes": ["serving/parcels/example/"], "read_prefixes": [],
                        "tile_read_prefixes": ["gold/vector-tiles/manifests/"]},
         "bake": {"write_prefixes": ["serving/parcels/example/"], "read_prefixes": [], "basin_reads": True},
         "other_bake": {"write_prefixes": ["serving/parcels/other/"], "read_prefixes": [], "basin_reads": True}}
# What the Lakekeeper stack's resolver writes (infra/aws-lakekeeper/probes/basin.py): synthetic ids.
SERVED = {"bake": {"table": "gold.example_versions", "snapshot": "101",
                   "prefix": "__r2_data_catalog/w-1/n-1/t-1/",
                   "metadata_location": "s3://foundation-platform-lakehouse-prod/__r2_data_catalog/w-1/n-1/t-1/metadata/00003.metadata.json"}}
TILE_BUCKET = "foundation-platform-tile-derivatives-prod"
MINT = f"{ACCOUNT}:mint-token"
NOW = datetime.datetime(2026, 11, 27, 8, 0, tzinfo=datetime.timezone.utc)
FUNCTION = "arn:aws:lambda:ap-northeast-2:091109217099:function:perfectory-platform-r2-vend"


class Cloudflare:
    """Cloudflare's API as the vendor asks it: whose token this is, and nothing else."""

    def __init__(self, refuse=False):
        self.calls, self.refuse = [], refuse

    def __call__(self, token, method, path, body=None):
        self.calls.append((token, path, body))
        if path == "/user/tokens/verify" or self.refuse:
            return 401, {"success": False, "errors": [{"code": 1000}]}
        # An account-owned token (perfectory-r2-vend-prod) verifies on the account's endpoint.
        assert path == f"/accounts/{ACCOUNT}/tokens/verify", path
        return 200, {"success": True, "result": {"id": "token-id"}}


def scope(credential):
    """What R2 reads out of a credential: {bucket, scope, prefixes, seconds}, its signature checked."""
    kind, _, jwt = base64.b64decode(credential["session_token"]).partition(b"/")
    head, claims, signature = jwt.split(b".")
    key = hashlib.sha256(b"mint-token").hexdigest().encode()
    assert kind == b"jwt" and credential["secret_access_key"] == hashlib.sha256(jwt).hexdigest()
    assert unbase64(signature) == hmac.new(key, head + b"." + claims, hashlib.sha256).digest()
    assert json.loads(unbase64(head)) == {"alg": "HS256", "typ": "JWT"}
    claims = json.loads(unbase64(claims))
    assert credential["access_key_id"] == claims["iss"] == "token-id"
    assert (claims["sub"], claims["aud"]) == (ACCOUNT, f"{ACCOUNT}.r2.cloudflarestorage.com")
    assert claims["paths"]["objectPaths"] == []
    return {"bucket": claims["bucket"], "scope": claims["scope"], "prefixes": claims["paths"]["prefixPaths"],
            "seconds": claims["exp"] - claims["iat"]}


def unbase64(value):
    return base64.urlsafe_b64decode(value + b"=" * (-len(value) % 4))


def ask(lane, call_name="credentials", cloudflare=None, mint=MINT, ttl=3600):
    return vend.vend(lane, call_name, LANES, BUCKET, ttl, mint, NOW, cloudflare or Cloudflare())


class TheLaneIsTheAlias(unittest.TestCase):
    def test_the_alias_names_the_lane(self):
        self.assertEqual(vend.lane_of(f"{FUNCTION}:writes", LANES), "writes")

    def test_no_alias_latest_an_unknown_alias_or_a_body_that_disagrees_is_refused(self):
        for arn, asked in ((FUNCTION, None), (f"{FUNCTION}:$LATEST", None), (f"{FUNCTION}:court_auction", None),
                           (f"{FUNCTION}:writes", "reads_too")):
            with self.assertRaises(vend.Refused, msg=arn):
                vend.lane_of(arn, LANES, asked)


class CredentialsOnTheLanesObjects(unittest.TestCase):
    def test_read_write_on_its_prefixes_with_one_lifetime_and_no_reader_when_it_reads_nothing(self):
        answer = ask("writes")
        self.assertEqual(scope(answer["writer"]), {"bucket": BUCKET, "scope": "object-read-write", "seconds": 3600,
                                                   "prefixes": LANES["writes"]["write_prefixes"]})
        self.assertEqual(answer["expiration"], "2026-11-27T09:00:00Z")
        self.assertEqual(answer["writer"]["expiration"], answer["expiration"])
        self.assertIsNone(answer["reader"])
        self.assertNotIn("tables", answer)

    def test_read_only_on_its_read_prefixes(self):
        answer = ask("reads_too")
        writer, reader = scope(answer["writer"]), scope(answer["reader"])
        self.assertEqual((writer["scope"], writer["prefixes"]), ("object-read-write", ["bronze/source=b__x/"]))
        self.assertEqual((reader["scope"], reader["prefixes"]), ("object-read-only", ["bronze/source=c__profile/"]))
        self.assertEqual(answer["reader"]["expiration"], answer["expiration"])

    def test_an_alias_that_only_reads_gets_no_writer(self):
        answer = ask("reads_only")
        reader = scope(answer["reader"])
        self.assertEqual((reader["scope"], reader["prefixes"]), ("object-read-only", ["control/by-pnu-gate-sample/"]))
        self.assertIsNone(answer["writer"])
        self.assertEqual(answer["reader"]["expiration"], answer["expiration"])


class ABakeLaneReadsItsOwnServedBasinTable(unittest.TestCase):
    """A bake lane whose packs still answer from a table
    on Basin is minted read-only on that one table's prefix, as the Lakekeeper stack's resolver wrote it, and told its
    table, snapshot and metadata file. A lane the resolver did not name, or one the package does not mark, gets no
    Basin read, and a prefix outside Basin's is refused."""

    def test_the_served_table_s_prefix_alone_and_its_metadata(self):
        answer = vend.vend("bake", "credentials", LANES, BUCKET, 3600, MINT, NOW, Cloudflare(), basin_tables=SERVED)
        writer, reader = scope(answer["writer"]), scope(answer["reader"])
        self.assertEqual((reader["scope"], reader["prefixes"]), ("object-read-only", ["__r2_data_catalog/w-1/n-1/t-1/"]))
        self.assertEqual(writer["prefixes"], ["serving/parcels/example/"])
        self.assertEqual(answer["basin"], {key: SERVED["bake"][key] for key in ("table", "snapshot", "metadata_location")})

    def test_no_read_for_a_lane_the_resolver_did_not_name_or_the_package_does_not_mark(self):
        for lane in ("other_bake", "writes"):
            cloudflare = Cloudflare()
            served = {**SERVED, lane: SERVED["bake"]} if lane == "writes" else SERVED
            answer = vend.vend(lane, "credentials", LANES, BUCKET, 3600, MINT, NOW, cloudflare, basin_tables=served)
            self.assertIsNone(answer["reader"], lane)
            self.assertNotIn("basin", answer)

    def test_a_prefix_outside_basin_is_refused(self):
        served = {"bake": {**SERVED["bake"], "prefix": "bronze/"}}
        with self.assertRaises(vend.Refused):
            vend.vend("bake", "credentials", LANES, BUCKET, 3600, MINT, NOW, Cloudflare(), basin_tables=served)

    def test_no_parameter_reads_as_none_served(self):
        class NotFound(Exception):
            pass

        def missing(Name):  # noqa: N803
            raise NotFound(Name)

        client = types.SimpleNamespace(get_parameter=missing, exceptions=types.SimpleNamespace(ParameterNotFound=NotFound))
        self.assertEqual(vend.served_basin_tables(client, "/x/basin/served_tables"), {})
        self.assertEqual(vend.served_basin_tables(client, ""), {})
        found = types.SimpleNamespace(get_parameter=lambda Name: {"Parameter": {"Value": json.dumps(SERVED)}},  # noqa: N803
                                      exceptions=types.SimpleNamespace(ParameterNotFound=NotFound))
        self.assertEqual(vend.served_basin_tables(found, "/x/basin/served_tables"), SERVED)


class ATileLaneGetsItsUnitOnTheTileBucket(unittest.TestCase):
    """W135: a tile lane's releases and prefix cache live on the tile derivatives
    bucket. It gets a read-write and a read-only pair there, each on its tile prefixes alone, beside its own pair on
    the lakehouse bucket; no other lane gets one."""

    def test_two_pairs_on_its_tile_prefixes_alone(self):
        answer = vend.vend("tiles", "credentials", LANES, BUCKET, 3600, MINT, NOW, Cloudflare(), tile_bucket=TILE_BUCKET)
        state, tiles = scope(answer["writer"]), answer["tile_derivatives"]
        self.assertEqual((state["bucket"], state["prefixes"]), (BUCKET, ["collector-state/tiles/"]))
        for role, permission in (("writer", "object-read-write"), ("reader", "object-read-only")):
            self.assertEqual(scope(tiles[role]), {"bucket": TILE_BUCKET, "scope": permission, "seconds": 3600,
                                                  "prefixes": LANES["tiles"]["tile_prefixes"]})
        self.assertEqual(tiles["bucket"], TILE_BUCKET)
        # One parent, so one access key id: the publisher tells the pairs apart by their session tokens.
        self.assertNotEqual(tiles["writer"]["session_token"], tiles["reader"]["session_token"])
        self.assertEqual({tiles["writer"]["expiration"], tiles["reader"]["expiration"]}, {answer["expiration"]})

    def test_a_lane_that_reads_the_map_s_lists_gets_no_pair_that_writes_there(self):
        tiles = vend.vend("tile_lists", "credentials", LANES, BUCKET, 3600, MINT, NOW, Cloudflare(),
                          tile_bucket=TILE_BUCKET)["tile_derivatives"]
        self.assertIsNone(tiles["writer"])
        self.assertEqual(scope(tiles["reader"]), {"bucket": TILE_BUCKET, "scope": "object-read-only", "seconds": 3600,
                                                  "prefixes": LANES["tile_lists"]["tile_read_prefixes"]})

    def test_no_other_lane_gets_a_tile_pair_and_a_tile_lane_needs_the_bucket(self):
        self.assertNotIn("tile_derivatives", vend.vend("writes", "credentials", LANES, BUCKET, 3600, MINT, NOW,
                                                      Cloudflare(), tile_bucket=TILE_BUCKET))
        with self.assertRaises(vend.Refused):
            ask("tiles")


class TheVendorRefuses(unittest.TestCase):
    def test_an_empty_scope_is_refused_never_widened_to_the_bucket(self):
        with self.assertRaises(vend.Refused):
            ask("no_scope")
        for prefixes in ([], [""]):
            with self.assertRaises(r2_credentials.MintError):
                r2_credentials.mint("t", ACCOUNT, BUCKET, "object-read-only", prefixes, 60, Cloudflare(), parent="p")

    def test_the_table_half_is_not_served(self):
        for lane, call in (("writes", "pin"), ("tables", "credentials"), ("writes", "revoke")):
            cloudflare = Cloudflare()
            with self.assertRaises(vend.Refused, msg=(lane, call)):
                ask(lane, call, cloudflare)
            self.assertEqual(cloudflare.calls, [], "nothing is asked for a call it refuses")

    def test_a_refusal_names_codes_never_a_value(self):
        with self.assertRaises(r2_credentials.MintError) as refused:
            ask("writes", cloudflare=Cloudflare(refuse=True))
        self.assertIn("1000", str(refused.exception))
        self.assertNotIn("mint-token", str(refused.exception))

    def test_inert_before_the_owner_places_the_token(self):
        for mint in (None, "", "no-colon", ":token", "account:"):
            cloudflare = Cloudflare()
            self.assertIn("inert", ask("writes", cloudflare=cloudflare, mint=mint))
            self.assertEqual(cloudflare.calls, [], "nothing is asked before it is placed")

    def test_only_object_permissions_and_a_bounded_lifetime(self):
        for permission, ttl in (("admin-read-write", 60), ("object-read-only", 0),
                                ("object-read-only", r2_credentials.MAX_TTL_SECONDS + 1)):
            with self.assertRaises(r2_credentials.MintError):
                r2_credentials.mint("t", ACCOUNT, "b", permission, ["p/"], ttl, Cloudflare(), parent="p")


class EveryCallIsLoggedWithoutAValue(unittest.TestCase):
    def handle(self, event, arn):
        client = types.SimpleNamespace(
            get_secret_value=lambda SecretId: {"SecretString": {"mint": MINT}[SecretId]},  # noqa: N803
            exceptions=types.SimpleNamespace(ResourceNotFoundException=KeyError))
        boto3 = types.SimpleNamespace(client=lambda name: client)
        env = {"BUCKET": BUCKET, "CREDENTIAL_TTL_SECONDS": "3600", "MINT_SECRET": "mint"}
        out = io.StringIO()
        with unittest.mock.patch.dict(os.environ, env), unittest.mock.patch.dict(sys.modules, {"boto3": boto3}), \
                unittest.mock.patch.object(vend, "lanes_of", lambda: LANES), \
                unittest.mock.patch.object(r2_credentials, "cloudflare", Cloudflare()), contextlib.redirect_stdout(out):
            answer = vend.handler(event, types.SimpleNamespace(invoked_function_arn=arn))
        return answer, out.getvalue()

    def test_the_log_line_is_the_lane_the_run_the_call_and_the_expiry(self):
        answer, logged = self.handle({"call": "credentials", "run_id": "run-1"}, f"{FUNCTION}:reads_too")
        record = json.loads(logged)["vend"]
        self.assertEqual((record["lane"], record["run_id"], record["call"]), ("reads_too", "run-1", "credentials"))
        self.assertEqual(record["expiration"], answer["expiration"])
        for value in ("mint-token", answer["writer"]["secret_access_key"], answer["writer"]["session_token"],
                      answer["reader"]["secret_access_key"]):
            self.assertNotIn(value, logged)

    def test_a_call_without_a_run_id_or_through_no_alias_is_refused_and_logged(self):
        for event, arn in (({"call": "credentials"}, f"{FUNCTION}:writes"),
                           ({"call": "credentials", "run_id": "r"}, FUNCTION),
                           ({"call": "pin", "run_id": "r"}, f"{FUNCTION}:writes")):
            answer, logged = self.handle(event, arn)
            self.assertIn("refused", answer)
            self.assertIn("refused", json.loads(logged)["vend"])


class TheStackFeedsTheVendorTheContractsLanes(unittest.TestCase):
    def test_the_function_gets_no_catalog_secret_and_each_lane_its_state_prefix(self):
        import aws_stack

        # 2026-11-28 (W109e): with eleven lanes the list measured 4,744 bytes, past Lambda's 4 KB of environment, and
        # the apply was refused. The environment holds fixed-size values only; the lanes are the package's lanes.json.
        variables = aws_stack.body("aws_lambda_function.r2_vend")["environment"][0]["variables"]
        # TILE_DERIVATIVES_BUCKET: the tile lanes' second bucket, one fixed name.
        # BASIN_PARAMETER: the one Lakekeeper-stack parameter it reads, Basin's served tables, until A9.
        self.assertEqual(sorted(variables), ["BASIN_PARAMETER", "BUCKET", "CREDENTIAL_TTL_SECONDS", "MINT_SECRET",
                                             "TILE_DERIVATIVES_BUCKET"])
        self.assertEqual(variables["TILE_DERIVATIVES_BUCKET"], "${local.tile_bucket}")
        package = aws_stack.body("data.archive_file.r2_vend")
        self.assertIn("local.vendor_lanes", aws_stack.references(package))
        self.assertIn("lanes.json", json.dumps(package))
        self.assertEqual(vend.LANES_FILE.name, "lanes.json")
        lanes = aws_stack.body("local.vendor_lanes")
        self.assertIn("local.collect.state_prefix", aws_stack.references(aws_stack.body("local.lane_writes")))
        self.assertNotIn("read_tables", json.dumps(lanes))
        # The map's lists of tiles: every tile lane writes them, the one lane that switches the edition reads them.
        lanes = " ".join(lanes.split())
        self.assertIn("tile_prefixes = try(concat(lane.tiles.r2_prefixes, local.tile_lists), [])", lanes)
        self.assertIn("tile_read_prefixes = id == local.collect.serving_edition_lane ? local.tile_lists : []", lanes)
        # The documents' one copy to the work store reaches every lane's: that same lane makes it, and no other.
        self.assertIn("if id == local.collect.serving_edition_lane &&", " ".join(aws_stack.body("local.served_copy").split()))

    def test_the_worker_smoke_alias_reads_the_gate_samples_only(self):
        import aws_stack

        # infra/aws-ci's role invokes the contract's vend_alias; the alias is the platform stack's.
        self.assertIn("local.contract.ci.cloudflare.vend_alias", aws_stack.references(aws_stack.body("local.by_pnu_smoke")))
        self.assertIn("local.by_pnu_smoke", aws_stack.references(aws_stack.body("aws_lambda_alias.by_pnu_smoke")))
        lanes = " ".join(aws_stack.body("local.vendor_lanes").split())
        self.assertIn('(local.by_pnu_smoke) = { write_prefixes = [] read_prefixes = [local.gate_samples] }', lanes)
        self.assertEqual(aws_stack.body("local.gate_samples"), "control/by-pnu-gate-sample/")
        # Each bake writes its own lane's sample and no other's; the publisher names the key.
        self.assertIn('lane.command == "run-by-pnu-bake" ? ["${local.gate_samples}${lane.environment.LANE}/"] : []',
                      " ".join(aws_stack.body("local.lane_writes").split()))
        layout = (PLATFORM / "crates/publisher/foundation-publisher-core/src/r2_layout/by_pnu.rs").read_text(encoding="utf-8")
        self.assertIn('"control/by-pnu-gate-sample/{}/{published_compact}-{}.json"', layout)


if __name__ == "__main__":
    unittest.main()
