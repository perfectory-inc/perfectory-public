#!/usr/bin/env python3
"""No private key body is committed, with or without its PEM header (W123).

The incident it prevents: until 2026-12-02 five test files (foundation-api, identity-api, the
identity platform's staff and service verifiers, gongzzang's verifier) carried the same RSA private
key. Its `-----BEGIN PRIVATE KEY-----` line was assembled by `format!` at run time, so gitleaks'
default `private-key` rule, which looks for that header, never saw it (W124 found it). Tests now
generate their key when they run.

This scans the tracked tree (not history; the old key is gone from the tree and was a test key
nothing trusts) for the base64 start of a DER private key: PKCS#8 RSA, PKCS#1 RSA, PKCS#8 EC P-256,
SEC1 EC and PKCS#8 Ed25519. A public key (SubjectPublicKeyInfo, `...AAOC...`) does not match.
"""

from __future__ import annotations

import re
import subprocess
import sys
from pathlib import Path

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "platforms/foundation-platform/orchestration/redaction"))
from redact import redact  # noqa: E402

KEY_BODY = re.compile(
    r"MII[A-Za-z0-9+/]{3}IBADANBgkqhkiG9w0BAQEFAASC"
    r"|MII[A-Za-z0-9+/]{3}IBAAKC[A-Za-z0-9+/]"
    r"|MIG[A-Za-z0-9+/]AgEAMBMGByqGSM49AgEG"
    r"|MHcCAQEEI[A-Za-z0-9+/]"
    r"|MC4CAQAwBQYDK2Vw" r"BCIEI"  # split so this file does not match itself
)


def main(argv: list[str]) -> int:
    root = Path(argv[1] if len(argv) > 1 else Path(__file__).resolve().parents[2])
    result = subprocess.run(
        ["git", "-C", str(root), "grep", "--cached", "-n", "-I", "-E", "-e", KEY_BODY.pattern],
        capture_output=True, check=False)
    if result.returncode not in (0, 1):
        raise SystemExit(f"git grep failed: {redact(result.stderr)}")
    hits = []
    for line in result.stdout.decode("utf-8", "replace").splitlines():
        path, number, _ = line.split(":", 2)
        hits.append(f"{path}:{number}: a private key body; generate test keys when the test runs")
    if hits:
        print("FAIL no-committed-private-key:\n  " + "\n  ".join(hits), file=sys.stderr)
        return 1
    print("OK no-committed-private-key")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
