#!/usr/bin/env python3
"""A release build imports only a build cache main attested, and only main writes one (NV-8, 2026-12-03).

The release package takes a push from any ref's workflow, and BuildKit reuses an imported cache's layers
as they are, so a buildcache-<image> tag another ref moved would have become a layer of a signed release.
scripts/deploy/foundation-release-build.py now resolves the tag to a digest, imports it by that digest only
when `gh attestation verify` shows the release workflow on refs/heads/main attested it, and builds cold
otherwise; a build that writes the cache pushes the digest it exported and records it for the attestation.
"""

from __future__ import annotations

import hashlib
import importlib.util
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[2]
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("foundation_release_build", ROOT / "scripts/deploy/foundation-release-build.py")
build = importlib.util.module_from_spec(spec)
spec.loader.exec_module(build)

CACHE_REF = "ghcr.io/example/foundation-release"
MANIFEST = b'{"schemaVersion":2,"config":{"mediaType":"application/vnd.buildkit.cacheconfig.v0"}}'
DIGEST = f"sha256:{hashlib.sha256(MANIFEST).hexdigest()}"


def answering(skopeo: int, gh: int):
    calls: list[list[str]] = []

    def run(command, **_):
        calls.append(command)
        code = skopeo if command[0] == "skopeo" else gh
        return subprocess.CompletedProcess(command, code, stdout=MANIFEST if command[0] == "skopeo" else "", stderr="")

    return calls, run


class SignedCache(unittest.TestCase):
    def signed(self, skopeo: int, gh: int) -> tuple[str | None, list[list[str]], str]:
        calls, run = answering(skopeo, gh)
        printed = io.StringIO()
        with mock.patch.object(build.subprocess, "run", run), redirect_stdout(printed):
            return build.signed_cache(CACHE_REF, "publisher"), calls, printed.getvalue()

    def test_a_digest_main_attested_is_imported_by_that_digest(self) -> None:
        imported, calls, _ = self.signed(0, 0)
        self.assertEqual(imported, f"{CACHE_REF}@{DIGEST}")
        verify = calls[1]
        signer = build.cache_signer()
        self.assertEqual(verify[:4], ["gh", "attestation", "verify", f"oci://{CACHE_REF}@{DIGEST}"])
        self.assertEqual(verify[verify.index("--source-ref") + 1], "refs/heads/main")
        self.assertEqual(signer["source_ref"], "refs/heads/main")
        self.assertEqual(verify[verify.index("--signer-workflow") + 1],
                         f"{signer['source_repository']}/.github/workflows/foundation-release-build.yml")

    def test_a_digest_nobody_on_main_attested_builds_cold(self) -> None:
        imported, _, printed = self.signed(0, 1)
        self.assertIsNone(imported)
        self.assertIn("did not attest; a cold build", printed)

    def test_no_tag_builds_cold_and_asks_nothing_else(self) -> None:
        imported, calls, _ = self.signed(1, 0)
        self.assertIsNone(imported)
        self.assertEqual([call[0] for call in calls], ["skopeo"])


class Buildx(unittest.TestCase):
    """The `docker buildx build` a build_image call makes, and the environment it runs with."""

    def buildx(self, imported: str | None, read_only: bool, dockerfile: str = "FROM rust\n",
               environment: dict[str, str] | None = None) -> list[str]:
        seen: list[list[str]] = []
        self.environment = None

        class Built(Exception):
            pass

        def run(*args, env=None, **_):
            seen.append(list(args))
            if args[:3] == ("docker", "buildx", "build"):
                self.environment = env
                raise Built
            return ""

        release = mock.Mock(BUILDKIT_IMAGE="moby/buildkit:v0@sha256:" + "0" * 64)
        # The job's environment without the store's keys, then the case's own.
        job = {name: value for name, value in os.environ.items() if name not in build.SCCACHE_SECRETS}
        with tempfile.TemporaryDirectory() as scratch, mock.patch.object(build, "run", run), \
                mock.patch.object(build, "signed_cache", return_value=imported), \
                mock.patch.object(build, "sccache_context", return_value=Path(scratch) / "sccache-context"), \
                mock.patch.dict("os.environ", {**job, **(environment or {})}, clear=True), \
                redirect_stdout(io.StringIO()):
            (Path(scratch) / "Dockerfile").write_text(dockerfile, encoding="utf-8")
            with self.assertRaises(Built):
                build.build_image(release, "publisher", str(Path(scratch) / "Dockerfile"), ".", {}, Path(scratch),
                                  Path(scratch), CACHE_REF, read_only, cache_subjects=Path(scratch) / "buildcache.sha256")
        return next(command for command in seen if command[:3] == ["docker", "buildx", "build"])


class BuildArguments(Buildx):
    """What BuildKit is told: the attested digest or no cache at all, and a local export only when writing."""

    def test_the_attested_digest_is_the_only_cache_read(self) -> None:
        command = self.buildx(f"{CACHE_REF}@{DIGEST}", read_only=True)
        self.assertIn(f"type=registry,ref={CACHE_REF}@{DIGEST}", command)
        self.assertNotIn("--cache-to", command)
        self.assertFalse(any(":buildcache-" in argument for argument in command))

    def test_a_cold_build_reads_no_cache(self) -> None:
        self.assertNotIn("--cache-from", self.buildx(None, read_only=True))

    def test_a_writing_build_exports_locally_never_to_the_tag(self) -> None:
        command = self.buildx(None, read_only=False)
        export = command[command.index("--cache-to") + 1]
        self.assertTrue(export.startswith("type=local,dest="), export)


STAGE = "FROM scratch AS sccache\nFROM rust\n"
KEYS = {"SCCACHE_R2_ENDPOINT": "https://example.invalid", "CI_SCCACHE_ACCESS_KEY_ID": "id",
        "CI_SCCACHE_SECRET_ACCESS_KEY": "secret"}


class CompilerCache(Buildx):
    """W126d: a Dockerfile with the empty stage `sccache` gets the pinned sccache in its place on every build, and the
    store's settings as a BuildKit secret only when the job holds the key; only a build that writes the BuildKit cache
    writes the store (root ADR-0294 path B, NV-8)."""

    def settings(self) -> str:
        return (self.environment or {}).get("PERFECTORY_SCCACHE_SETTINGS", "")

    def test_a_dockerfile_without_the_stage_gets_neither(self) -> None:
        command = self.buildx(None, read_only=False, environment=KEYS)
        self.assertFalse([argument for argument in command if argument.startswith("sccache=")])
        self.assertNotIn("--secret", command)

    def test_main_s_build_writes_the_store(self) -> None:
        command = self.buildx(None, read_only=False, dockerfile=STAGE, environment=KEYS)
        self.assertIn("--build-context", command)
        self.assertTrue([argument for argument in command if argument.startswith("sccache=")])
        self.assertIn("id=sccache,env=PERFECTORY_SCCACHE_SETTINGS", command)
        self.assertIn("export SCCACHE_S3_RW_MODE=READ_WRITE\n", self.settings())
        self.assertIn("export SCCACHE_BUCKET=perfectory-sccache\n", self.settings())
        # Never the retired read-write key's prefix (<channel>/): nothing a pull request wrote is read.
        self.assertIn("export SCCACHE_S3_KEY_PREFIX=main-written/release\n", self.settings())
        self.assertIn("export RUSTC_WRAPPER=/opt/sccache/sccache\n", self.settings())

    def test_a_build_that_writes_no_cache_only_reads_the_store(self) -> None:
        self.buildx(None, read_only=True, dockerfile=STAGE, environment=KEYS)
        self.assertIn("export SCCACHE_S3_RW_MODE=READ_ONLY\n", self.settings())

    def test_without_the_key_the_binary_still_comes_in_so_the_layers_keep_their_key(self) -> None:
        command = self.buildx(None, read_only=True, dockerfile=STAGE)
        self.assertTrue([argument for argument in command if argument.startswith("sccache=")])
        self.assertNotIn("--secret", command)
        self.assertIsNone(self.environment)

    def test_the_rust_release_images_declare_the_stage_and_source_the_secret(self) -> None:
        for dockerfile in ("services/foundation-outbox-publisher/Dockerfile.lakehouse-control",
                           "services/foundation-api/Dockerfile"):
            text = (build.PLATFORM / dockerfile).read_text(encoding="utf-8")
            self.assertRegex(text, build.SCCACHE_STAGE)
            for line in [line for line in text.splitlines() if "cargo build" in line or "cargo chef cook" in line]:
                self.assertTrue(line.lstrip().startswith("&& cargo"), f"{dockerfile}: {line}")
            self.assertIn("--mount=type=secret,id=sccache --mount=type=bind,from=sccache,target=/opt/sccache", text)
            # A key the store refuses fails sccache's server start (v0.18.0 src/server.rs storage check), and the
            # client then fails every compile (src/commands.rs): each RUN starts the server and drops the wrapper.
            sources = [line for line in text.splitlines() if ". /run/secrets/sccache" in line]
            self.assertTrue(sources, dockerfile)
            for line in sources:
                self.assertIn('"$RUSTC_WRAPPER" --start-server || unset RUSTC_WRAPPER; fi', line, dockerfile)


class CacheRefused(unittest.TestCase):
    """2026-12-10 15:49Z the release build 48579365714 failed after compiling the publisher: ghcr.io refused the job's
    token for the cached layers the final stage counted on. A cache that cannot be read costs a full build (root
    ADR-0276 §14): the build runs once more without it, and any other failure is the build's own."""

    REFUSED = ("#44 ERROR: failed to copy: httpReadSeeker: failed open: failed to authorize: "
               "failed to fetch oauth token: denied: denied\n")

    def builds(self, imported: str | None, failure: str) -> list[list[str]]:
        builds: list[list[str]] = []

        class Built(Exception):
            pass

        def run(*args, **_):
            if args[:3] == ("docker", "buildx", "build"):
                builds.append(list(args))
                if len(builds) == 1:
                    raise subprocess.CalledProcessError(1, list(args), output=failure)
                raise Built
            return ""

        release = mock.Mock(BUILDKIT_IMAGE="moby/buildkit:v0@sha256:" + "0" * 64)
        with tempfile.TemporaryDirectory() as scratch, mock.patch.object(build, "run", run), \
                mock.patch.object(build, "signed_cache", return_value=imported), redirect_stdout(io.StringIO()):
            (Path(scratch) / "Dockerfile").write_text("FROM rust\n", encoding="utf-8")
            with self.assertRaises((Built, subprocess.CalledProcessError)):
                build.build_image(release, "publisher", str(Path(scratch) / "Dockerfile"), ".", {}, Path(scratch),
                                  Path(scratch), CACHE_REF, True)
        return builds

    def test_a_refused_cache_is_built_again_without_it(self) -> None:
        first, second = self.builds(f"{CACHE_REF}@{DIGEST}", self.REFUSED)
        self.assertIn("--cache-from", first)
        self.assertNotIn("--cache-from", second)

    def test_a_failure_of_the_build_itself_is_not_built_again(self) -> None:
        self.assertEqual(len(self.builds(f"{CACHE_REF}@{DIGEST}", "error[E0425]: cannot find value\n")), 1)

    def test_a_cold_build_the_registry_refuses_is_not_built_again(self) -> None:
        self.assertEqual(len(self.builds(None, self.REFUSED)), 1)

    def test_a_kept_run_streams_its_output_and_keeps_it_on_failure(self) -> None:
        printed = io.StringIO()
        with redirect_stdout(printed), self.assertRaises(subprocess.CalledProcessError) as failed:
            build.run(sys.executable, "-c", "import sys; print('denied'); sys.stderr.write('refused\\n'); sys.exit(3)",
                      keep=True)
        self.assertEqual(failed.exception.returncode, 3)
        self.assertIn("denied", printed.getvalue())
        self.assertIn("denied", failed.exception.output)
        self.assertIn("refused", failed.exception.output)


class PushCache(unittest.TestCase):
    def push(self, pushed_digest: str, index: bool = True, refused: bool = False) -> tuple[str, Path]:
        with tempfile.TemporaryDirectory() as scratch:
            exported = Path(scratch) / "cache-publisher"
            exported.mkdir()
            if index:
                (exported / "index.json").write_text(json.dumps({"manifests": [{"digest": DIGEST}]}), encoding="utf-8")
            subjects = Path(scratch) / "buildcache.sha256"

            def run(*args, **_):
                if refused:
                    raise subprocess.CalledProcessError(1, list(args))
                Path(args[args.index("--digestfile") + 1]).write_text(pushed_digest + "\n", encoding="utf-8")
                return ""

            with mock.patch.object(build, "run", run), redirect_stdout(io.StringIO()):
                build.push_cache(CACHE_REF, "publisher", exported, subjects)
            return (subjects.read_text(encoding="utf-8") if subjects.exists() else ""), exported

    def test_the_exported_digest_is_the_one_attested(self) -> None:
        recorded, _ = self.push(DIGEST)
        self.assertEqual(recorded, f"{DIGEST.split(':')[1]}  buildcache-publisher\n")

    def test_a_push_that_lands_another_digest_stops_the_build(self) -> None:
        with self.assertRaises(ValueError):
            self.push("sha256:" + "f" * 64)

    def test_a_failed_export_attests_nothing(self) -> None:
        recorded, _ = self.push(DIGEST, index=False)
        self.assertEqual(recorded, "")

    def test_a_refused_push_attests_nothing_and_the_release_goes_on(self) -> None:
        recorded, _ = self.push(DIGEST, refused=True)
        self.assertEqual(recorded, "")


if __name__ == "__main__":
    unittest.main()
