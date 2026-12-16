"""A run exchanges its catalog client's token once and hands it to every command it starts (aws/catalog_tokens.py,
collect_lane.run_catalog_client): 2026-12-16 a run asked Cognito 2 to 13 times, one token per publisher process."""

import base64
import io
import json
import pathlib
import sys
import unittest
from unittest import mock

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "orchestration" / "dagster" / "aws"))
import catalog_tokens  # noqa: E402
import collect_lane  # noqa: E402

URI, CLIENT, SECRET, SCOPE = "https://issuer.invalid/oauth2/token", "lane-client", "not-a-secret", "lakekeeper-prod/catalog"
KEY = f"{URI}\n{CLIENT}\n{SCOPE}"


def store(now):
    asked = []

    def exchange(token_uri, client_id, secret, scope):
        asked.append((token_uri, client_id, secret, scope))
        return f"token-{len(asked)}", now[0] + 3600

    return catalog_tokens.RunTokens(exchange=exchange, clock=lambda: now[0]), asked


class RunTokensTest(unittest.TestCase):
    def test_every_command_of_a_run_takes_the_one_token_in_the_publisher_s_shape(self):
        tokens, asked = store([1_000_000])
        first, second = tokens.handed(URI, CLIENT, SECRET, SCOPE), tokens.handed(URI, CLIENT, SECRET, SCOPE)
        self.assertEqual(asked, [(URI, CLIENT, SECRET, SCOPE)])
        self.assertEqual(first, second)
        self.assertEqual(json.loads(first), {KEY: {"authorization": "Bearer token-1", "exp": 1_003_600}})

    def test_a_token_near_its_end_is_exchanged_again_for_the_commands_started_after(self):
        now = [1_000_000]
        tokens, asked = store(now)
        tokens.handed(URI, CLIENT, SECRET, SCOPE)
        now[0] += 3600 - catalog_tokens.HANDED_TOKEN_MIN_SECONDS - 1
        tokens.handed(URI, CLIENT, SECRET, SCOPE)
        self.assertEqual(len(asked), 1)
        now[0] += 2
        self.assertIn("token-2", tokens.handed(URI, CLIENT, SECRET, SCOPE))
        self.assertEqual(len(asked), 2)

    def test_a_failed_exchange_hands_nothing_and_each_command_exchanges_its_own(self):
        def refused(*_):
            raise OSError("the token endpoint refused")

        self.assertIsNone(catalog_tokens.RunTokens(exchange=refused).handed(URI, CLIENT, SECRET, SCOPE))

    def test_a_lane_without_a_catalog_client_is_handed_nothing(self):
        tokens, asked = store([0])
        self.assertIsNone(tokens.handed("", "", "", ""))
        self.assertEqual(asked, [])

    def test_a_token_expires_at_its_jwt_exp_else_at_what_the_endpoint_said(self):
        claims = base64.urlsafe_b64encode(json.dumps({"exp": 1_234_567}).encode()).decode().rstrip("=")
        self.assertEqual(catalog_tokens.token_expiry(f"head.{claims}.signature", 99), 1_234_567)
        self.assertEqual(catalog_tokens.token_expiry("opaque", 99.5), 99)

    def test_the_exchange_is_one_client_credentials_post(self):
        seen = {}

        class Answer(io.BytesIO):
            def __enter__(self):
                return self

            def __exit__(self, *_):
                return False

        def opener(request, timeout):
            seen.update(method=request.get_method(), body=request.data.decode(),
                        authorization=request.get_header("Authorization"))
            return Answer(json.dumps({"access_token": "opaque", "expires_in": 3600}).encode())

        token, exp = catalog_tokens.exchange_token(URI, CLIENT, SECRET, SCOPE, opener=opener)
        self.assertEqual(token, "opaque")
        self.assertGreater(exp, 0)
        self.assertEqual((seen["method"], seen["body"]),
                         ("POST", "grant_type=client_credentials&scope=lakekeeper-prod%2Fcatalog"))
        self.assertEqual(seen["authorization"], "Basic " + base64.b64encode(f"{CLIENT}:{SECRET}".encode()).decode())


class RunCatalogClientTest(unittest.TestCase):
    def test_every_command_s_catalog_client_carries_the_run_s_token(self):
        client = {collect_lane.env_name("LAKEHOUSE_CATALOG_CLIENT_TOKEN_URI"): URI,
                  collect_lane.env_name("LAKEHOUSE_CATALOG_CLIENT_ID"): CLIENT,
                  collect_lane.env_name("LAKEHOUSE_CATALOG_CLIENT_SECRET"): SECRET,
                  collect_lane.env_name("LAKEHOUSE_CATALOG_CLIENT_SCOPE"): SCOPE}
        tokens, asked = store([1_000_000])
        with mock.patch.object(collect_lane, "catalog_client", return_value=client), \
                mock.patch.object(collect_lane, "RUN_TOKENS", tokens):
            env = collect_lane.run_catalog_client(None, "a_lane")
            collect_lane.run_catalog_client(None, "a_lane")
        self.assertEqual(len(asked), 1)
        handed = env.pop(collect_lane.env_name("LAKEHOUSE_CATALOG_HANDED_TOKENS"))
        self.assertEqual(env, client)
        self.assertEqual(json.loads(handed)[KEY]["authorization"], "Bearer token-1")

    def test_a_lane_without_a_client_gets_no_token(self):
        with mock.patch.object(collect_lane, "catalog_client", return_value={}):
            self.assertEqual(collect_lane.run_catalog_client(None, "a_lane"), {})


if __name__ == "__main__":
    unittest.main()
