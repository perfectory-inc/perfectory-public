#!/usr/bin/env python3
"""One JWKS verifier per area, holding the root contract's refresh rule (W123).

The incident it prevents: the 2026-12-02 audit found four Zitadel JWKS caches. gongzzang's refetched
the issuer's keys for every `kid` it did not hold, with no minimum interval, so any caller could make
the API call the identity provider on every request. The identity platform held the same code twice.
Each area now has exactly one verifier, listed in `tools/token-verification.contract.json`, on
`jsonwebtoken`'s `JwkSet` (Rust) or jose's `createRemoteJWKSet` (TypeScript).

A tree is refused when:

- a listed verifier is missing, or does not declare the contract's values: Rust
  `const UNKNOWN_KID_REFRESH_MIN_INTERVAL: Duration = Duration::from_secs(N)` and
  `const JWKS_CACHE_MAX_AGE: Duration = Duration::from_secs(N)`; TypeScript `cooldownDuration: N` and
  `cacheMaxAge: N` in milliseconds;
- any other tracked Rust, TypeScript or JavaScript source fetches or models a key set itself: it
  reads `jwks_uri`, decodes a `JwkSet`, declares its own `Jwk`/`Jwks` struct, builds a key from
  `from_rsa_components(`, calls `createRemoteJWKSet(` or a library `fetch_async(` of a key set.

Test code is not application code: files under a `tests/` directory, `*_tests.rs`, `*.test.ts(x)`
and the part of a Rust file from its `#[cfg(test)] mod` on are not scanned. A library client that
fetches per sign-in, not per request (`library_clients` in the contract), names its reason there.
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "platforms/foundation-platform/orchestration/redaction"))
from redact import redact  # noqa: E402

CONTRACT = "tools/token-verification.contract.json"
SOURCE_SUFFIXES = (".rs", ".ts", ".tsx", ".js", ".mjs", ".cjs")
MARKERS = re.compile(
    r"\bjwks_uri\b|json::<\s*JwkSet\s*>|\bstruct\s+Jwks?\s*[{<]|from_rsa_components\(|"
    r"createRemoteJWKSet\(|JsonWebKeySet::fetch_async\("
)
RUST_TESTS = re.compile(r"(?m)^[ \t]*#\[cfg\(test\)\][ \t]*\n[ \t]*(pub(\([^)]*\))?[ \t]+)?mod[ \t]+\w+")
RUST_CONSTANT = r"const\s+{name}\s*:\s*(?:std::time::)?Duration\s*=\s*(?:std::time::)?Duration::from_secs\((\d+)\)"
TS_OPTION = r"\b{name}\s*:\s*([\d_]+)"


def is_test_path(path: str) -> bool:
    parts = path.split("/")
    name = parts[-1]
    return ("tests" in parts[:-1] or name.endswith("_tests.rs") or name == "tests.rs"
            or re.search(r"\.test\.[cm]?[jt]sx?$", name) is not None)


def application_text(path: str, text: str) -> str:
    if path.endswith(".rs"):
        match = RUST_TESTS.search(text)
        if match:
            return text[:match.start()]
    return text


def tracked_sources(root: Path) -> list[str]:
    result = subprocess.run(["git", "-C", str(root), "ls-files", "-z"], capture_output=True, check=False)
    if result.returncode != 0:
        raise SystemExit(f"git ls-files failed: {redact(result.stderr)}")
    return [p for p in result.stdout.decode("utf-8").split("\0") if p.endswith(SOURCE_SUFFIXES)]


def check_verifier(root: Path, entry: dict, contract: dict) -> list[str]:
    path = entry["path"]
    file = root / path
    if not file.is_file():
        return [f"{path}: listed as a verifier but missing"]
    text = file.read_text(encoding="utf-8")
    interval = contract["unknown_kid_refresh_min_interval_seconds"]
    max_age = contract["jwks_cache_max_age_seconds"]
    if entry["language"] == "rust":
        wanted = {"UNKNOWN_KID_REFRESH_MIN_INTERVAL": interval, "JWKS_CACHE_MAX_AGE": max_age}
        pattern, unit = RUST_CONSTANT, 1
    else:
        wanted = {"cooldownDuration": interval, "cacheMaxAge": max_age}
        pattern, unit = TS_OPTION, 1000
    problems = []
    for name, seconds in wanted.items():
        found = re.findall(pattern.format(name=name), text)
        values = {int(value.replace("_", "")) for value in found}
        if values != {seconds * unit}:
            problems.append(f"{path}: {name} must be {seconds * unit} ({CONTRACT}); found {sorted(values) or 'none'}")
    return problems


def main(argv: list[str]) -> int:
    root = Path(argv[1] if len(argv) > 1 else Path(__file__).resolve().parents[2])
    contract = json.loads((root / CONTRACT).read_text(encoding="utf-8"))
    allowed = {entry["path"] for entry in contract["verifiers"]}
    allowed |= {entry["path"] for entry in contract.get("library_clients", [])}
    problems: list[str] = []
    for entry in contract["verifiers"]:
        problems += check_verifier(root, entry, contract)
    for entry in contract.get("library_clients", []):
        if not entry.get("reason", "").strip():
            problems.append(f"{entry['path']}: a library client needs its reason")
    for path in tracked_sources(root):
        if path in allowed or is_test_path(path):
            continue
        file = root / path
        if not file.is_file():
            continue
        text = application_text(path, file.read_text(encoding="utf-8", errors="replace"))
        match = MARKERS.search(text)
        if match:
            line = text.count("\n", 0, match.start()) + 1
            problems.append(f"{path}:{line}: fetches or models a JWKS itself (`{match.group(0)}`); "
                            f"use the area's verifier listed in {CONTRACT}")
    if problems:
        print("FAIL one-jwks-verifier:\n  " + "\n  ".join(problems), file=sys.stderr)
        return 1
    print(f"OK one-jwks-verifier ({len(contract['verifiers'])} verifiers)")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
