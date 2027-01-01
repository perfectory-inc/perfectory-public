"""The shared redaction (orchestration/redaction/redact.py; incident W129 run 3f50b0f7: a subprocess's stderr echoed an AWS
session token). Every secret shape is masked; digests and plain words stay, so an error still says what failed."""

from __future__ import annotations

import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "redaction"))
from redact import REDACTED, redact  # noqa: E402

# Synthetic shapes only (no real credential): the lengths and prefixes are AWS's and R2's.
SESSION = "IQoJb3JpZ2luX2VjEA" + "Qx9/+Zk" * 52
SECRET_SHAPE = "".join(("abcdABCD1234", "/efgh+IJKL5678", "mnopQRSTuvwx"))
# Built at run time, so no key-shaped literal sits in the repository (the commit hook's gitleaks refuses one).
SESSION_KEY_ID = "AS" + "IA" + "ABCDEFGHIJKLMNOP"
LONG_KEY_ID = "AK" + "IA" + "ABCDEFGHIJKLMNOP"


class SecretShapesAreMasked(unittest.TestCase):
    def test_each_shape(self) -> None:
        for text, kept in (
            (f"ExpiredToken {SESSION_KEY_ID}", "ExpiredToken"),
            (f"{LONG_KEY_ID} denied", "denied"),
            (f"AWS_SECRET_ACCESS_KEY={SECRET_SHAPE}", "AWS_SECRET_ACCESS_KEY="),
            (f'{{"SessionToken": "{SESSION}", "Expiration": "2099"}}', '"Expiration": "2099"'),
            (f"aws_session_token: {SESSION}", "aws_session_token:"),
            ("FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY=" + "f" * 64, "FOUNDATION_PLATFORM"),
            ("connect postgres://foundation_api:s3cr3t-pass@db:5432/foundation failed", "db:5432/foundation failed"),
            ("Authorization: Bearer abcdefghijklmnop.qrstuvwx", "Authorization: Bearer"),
            ("token eyJhbGciOiJIUzI1.eyJzdWIiOiIxMjM0.c2lnbmF0dXJlMTIz", "token"),
            ("-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaA\n-----END OPENSSH PRIVATE KEY-----", ""),
            (f"stray {SESSION} end", "stray"),
        ):
            with self.subTest(text=text[:40]):
                out = redact(text)
                self.assertIn(REDACTED, out)
                self.assertIn(kept, out)
                for secret in (SESSION_KEY_ID, LONG_KEY_ID, SECRET_SHAPE, SESSION, "s3cr3t-pass", "f" * 64,
                               "abcdefghijklmnop.qrstuvwx", "c2lnbmF0dXJlMTIz", "b3BlbnNzaA"):
                    self.assertNotIn(secret, out)

    def test_bytes_and_none(self) -> None:
        self.assertEqual(redact(None), "")
        self.assertNotIn(SESSION_KEY_ID, redact(f"key {SESSION_KEY_ID}".encode()))


class WhatAnErrorIsAboutStays(unittest.TestCase):
    def test_digests_words_and_paths(self) -> None:
        for text in ("image sha256:" + "a" * 64, "commit " + "b" * 40, "table silver.parcel not found",
                     "basic settings were read", "FAIL aws-stack: tofu plan of platform failed (exit 1)",
                     "s3://bucket/control/evidence/ledger_move/2026-12-04-industrial-complex.jsonl.gz",
                     "bronze/source=industrylandorkr__industrial_complex_list/" + "Abc123/" * 30 + "part-0.parquet"):
            with self.subTest(text=text[:40]):
                self.assertEqual(redact(text), text)


if __name__ == "__main__":
    unittest.main()
