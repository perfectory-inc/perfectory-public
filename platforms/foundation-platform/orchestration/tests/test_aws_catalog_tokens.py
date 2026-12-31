"""A lane, the checks and the maintenance enter the catalog as the role of their own task (catalog_tokens.py)."""

import datetime
import io
import json
import os
import subprocess
import sys
import unittest
import urllib.error
import urllib.request
from unittest import mock

from foundation_dagster import catalog_tokens


class Refused(Exception):
    response = {"Error": {"Code": "AccessDenied", "Message": "tok-1 may not be said"}}


class TheWindowOfARole(unittest.TestCase):
    """What failing this prevents: a token anyone but this task can ask for, one said in a log, or a step that goes on
    without one."""

    def setUp(self):
        self.asked, self.refuses = [], False
        sts = mock.Mock()
        sts.get_web_identity_token.side_effect = self.token
        catalog_tokens.window.cache_clear()
        self.addCleanup(catalog_tokens.window.cache_clear)
        with mock.patch("boto3.client", return_value=sts):
            self.address = catalog_tokens.window("the-catalog")

    def token(self, **asked):
        if self.refuses:
            raise Refused
        self.asked.append(asked)
        # As short as a test of what asks again makes it: what it says is what AWS said.
        return {"WebIdentityToken": f"tok-{len(self.asked)}",
                "Expiration": datetime.datetime.now(datetime.UTC) + datetime.timedelta(seconds=60)}

    def ask(self):
        # What it is asked for is not read: the audience is the window's own.
        request = urllib.request.Request(self.address, data=b"grant_type=client_credentials&scope=another", method="POST")
        with urllib.request.urlopen(request, timeout=5) as answer:
            return json.loads(answer.read())

    def test_each_asking_gets_a_new_token_for_the_one_catalog(self):
        self.assertTrue(self.address.startswith("http://127.0.0.1:"))
        first, second = self.ask(), self.ask()
        self.assertEqual([first["access_token"], second["access_token"]], ["tok-1", "tok-2"])
        self.assertIn(first["expires_in"], range(50, 61))
        self.assertEqual(self.asked, [{"Audience": ["the-catalog"], "DurationSeconds": 540, "SigningAlgorithm": "RS256"}] * 2)
        self.assertEqual(catalog_tokens.window("the-catalog"), self.address, "one a process")

    def test_a_refusal_fails_the_engine_and_says_the_code_alone(self):
        with mock.patch("sys.stderr", new=io.StringIO()) as said:
            self.ask()
            self.refuses = True
            with self.assertRaises(urllib.error.HTTPError) as raised:
                self.ask()
        self.assertEqual(raised.exception.code, 503)
        self.assertEqual(said.getvalue(), "the role got no token for the-catalog: AccessDenied\n")

    def test_a_command_that_is_a_task_of_its_own_gets_the_address_and_its_exit_is_the_task_s(self):
        said = "import os, sys; print(os.environ['ITS_TOKEN_URI']); sys.exit(7)"
        ran = subprocess.run([sys.executable, catalog_tokens.__file__, "the-catalog", "ITS_TOKEN_URI", sys.executable, "-c", said],
                             env={**os.environ, "AWS_DEFAULT_REGION": "ap-northeast-2"}, capture_output=True, text=True, check=False)
        self.assertEqual(ran.returncode, 7, ran.stderr)
        self.assertRegex(ran.stdout, r"^http://127\.0\.0\.1:\d+/token$")


if __name__ == "__main__":
    unittest.main()
