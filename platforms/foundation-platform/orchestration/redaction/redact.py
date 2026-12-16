"""Mask what looks like a credential in text a program is about to print, log or raise (W130; incident: W129, run
3f50b0f7, a subprocess's stderr echoed an AWS session token into a run's message).

`redact(text)` replaces each secret-shaped part with REDACTED and leaves the rest, so an error still says what failed.
Every message, log line or exception that carries a subprocess's stdout or stderr passes through it
(tools/semgrep/rules/subprocess-output-is-redacted.yml refuses one that does not).

It looks for shapes, not values: the host's own credential values are another tool's (scripts/ops/
redact-logged-credentials.py). The shapes:

- AWS access key ids (AKIA, ASIA and the other IAM prefixes, 20 characters);
- a value after a credential's name: `NAME=value`, `NAME: value`, `"Name": "value"` where the name says secret, token,
  password, passphrase, credential, private key, access key or API key (AWS's SecretAccessKey and SessionToken, the
  R2 key pairs, every FOUNDATION_* secret setting);
- an Authorization header's bearer or basic value, and a URL's user:password@;
- JSON web tokens, PEM private key blocks;
- base64-like runs of 100 characters and more (AWS session tokens are several hundred).

Digests (`sha256:` and 40- or 64-hex commit and content hashes) are not masked: they are what an error is about.

Stdlib only, one file: the host's release tree and the AWS code location both carry orchestration/dags (the deploy
scripts put it on sys.path: scripts/deploy/job_orchestrator.py; orchestration/dagster/Dockerfile.aws copies
orchestration), and the repository's CI scripts import it by that path.
"""

from __future__ import annotations

import re

REDACTED = "<redacted>"

_NAME = r"[A-Za-z0-9_.-]*(?:secret|token|password|passwd|passphrase|credential|private[_-]?key|access[_-]?key|api[_-]?key)[A-Za-z0-9_.-]*"

_PATTERNS = (
    # PEM private keys, whole block.
    (re.compile(r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----", re.S), REDACTED),
    # Authorization values.
    (re.compile(r"(?i)\b(bearer|basic)\s+[A-Za-z0-9._~+/=-]{16,}"), r"\1 " + REDACTED),
    # A URL's user:password@.
    (re.compile(r"(?i)\b([a-z][a-z0-9+.-]*://[^\s/:@]+):[^\s/@]+@"), r"\1:" + REDACTED + "@"),
    # JSON: "SecretAccessKey": "value" and other credential-named keys.
    (re.compile(r'(?i)("' + _NAME + r'"\s*:\s*")[^"]*(")'), r"\1" + REDACTED + r"\2"),
    # NAME=value, NAME: value (environment, command lines, YAML).
    (re.compile(r"(?i)\b(" + _NAME + r")(\s*[=:]\s*)(['\"]?)[^\s'\",;&]+"), r"\1\2\3" + REDACTED),
    # JSON web tokens.
    (re.compile(r"\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}"), REDACTED),
    # AWS access key ids.
    (re.compile(r"\b(?:AKIA|ASIA|AGPA|AIDA|AROA|ANPA|ANVA|AIPA|APKA|ABIA|ACCA)[A-Z0-9]{16}\b"), REDACTED),
)
# Long standard-base64 runs (session tokens are several hundred characters, padded with = at the end only). A run of
# hex only is a digest; a run without upper case, lower case and digits together is not a token; an object key has
# `_`, `-`, `.` or a `=` inside, so it never is one run.
_LONG = re.compile(r"(?<![A-Za-z0-9+/=_.-])[A-Za-z0-9+/]{100,}={0,2}(?![A-Za-z0-9+/=_.-])")


def _long(match: re.Match) -> str:
    value = match.group(0)
    mixed = re.search(r"[a-z]", value) and re.search(r"[A-Z]", value) and re.search(r"[0-9]", value)
    return REDACTED if mixed and not re.fullmatch(r"[0-9a-fA-F]+", value) else value


def redact(text: object) -> str:
    """`text` (str, bytes or anything printable; None is empty) with every secret-shaped part replaced."""
    if text is None:
        return ""
    if isinstance(text, bytes):
        text = text.decode("utf-8", errors="replace")
    text = str(text)
    for pattern, replacement in _PATTERNS:
        text = pattern.sub(replacement, text)
    return _LONG.sub(_long, text)
