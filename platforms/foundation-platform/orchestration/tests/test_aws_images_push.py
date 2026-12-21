"""The AWS images' push (scripts/deploy/aws-images-record.py push): GHCR's read-after-push lag is waited out.

GHCR answered a tag read a second after its push with "manifest unknown" (foundation-release-build 48643212632,
e3a551ed9, 2026-12-10) and skopeo's --retry-times does not retry that answer. The push's own digest (--digestfile) is
the first check, then the registry is read back by digest after release-push.sh's delays.
"""

from __future__ import annotations

import hashlib
import importlib.util
import json
import os
import pathlib
import subprocess
import tempfile
import unittest
from unittest import mock

ROOT = pathlib.Path(__file__).resolve().parents[4]
MANIFEST = b'{"schemaVersion":2,"mediaType":"application/vnd.oci.image.manifest.v1+json"}'
DIGEST = "sha256:" + hashlib.sha256(MANIFEST).hexdigest()


def load():
    spec = importlib.util.spec_from_file_location("aws_images_record_push", ROOT / "scripts" / "deploy" / "aws-images-record.py")
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class ThePush(unittest.TestCase):
    def setUp(self) -> None:
        self.module = load()
        self.layout = pathlib.Path(tempfile.mkdtemp())
        self.calls: list[list[str]] = []

    def registry(self, pushed: str, unknown_reads: int):
        reads = {"left": unknown_reads}

        def answer(args, **kwargs):
            args = list(args)
            self.calls.append(args)
            if args[:2] == ["skopeo", "copy"]:
                pathlib.Path(args[args.index("--digestfile") + 1]).write_text(pushed + "\n", encoding="utf-8")
                return subprocess.CompletedProcess(args, 0, stdout="" if kwargs.get("text") else b"")
            if reads["left"] > 0:
                reads["left"] -= 1
                return subprocess.CompletedProcess(args, 1, stdout=b"", stderr=b"manifest unknown")
            return subprocess.CompletedProcess(args, 0, stdout=MANIFEST)
        return answer

    def push(self, pushed: str, unknown_reads: int, delays: tuple[int, ...] = (1, 2, 4)) -> None:
        with mock.patch.object(self.module.subprocess, "run", side_effect=self.registry(pushed, unknown_reads)), \
                mock.patch.object(self.module.time, "sleep"), mock.patch.object(self.module, "READ_DELAYS", delays):
            self.module.push(self.layout, "aws-publisher-arm64", DIGEST, "ghcr.io/example/release:abc-aws-publisher-arm64")

    def test_a_manifest_the_registry_does_not_show_yet_is_read_again_by_its_digest(self) -> None:
        self.push(DIGEST, unknown_reads=2)
        reads = [call for call in self.calls if call[:2] == ["skopeo", "inspect"]]
        self.assertEqual(len(reads), 3)
        self.assertEqual({call[-1] for call in reads}, {f"docker://ghcr.io/example/release@{DIGEST}"})
        copy = next(call for call in self.calls if call[:2] == ["skopeo", "copy"])
        self.assertIn("--preserve-digests", copy)

    def test_a_push_that_went_up_as_another_digest_fails(self) -> None:
        with self.assertRaises(SystemExit) as failed:
            self.push("sha256:" + "f" * 64, unknown_reads=0)
        self.assertIn("went up as", str(failed.exception))

    def test_a_manifest_never_readable_fails_after_the_last_delay(self) -> None:
        with self.assertRaises(SystemExit) as failed:
            self.push(DIGEST, unknown_reads=10)
        self.assertIn("not readable", str(failed.exception))

    def test_a_tagged_index_takes_its_digest_from_the_pushed_bytes_and_reads_back_by_digest_only(self) -> None:
        # foundation-release-build 50729620502 (04677dac35, 2026-12-21): the tag read right after imagetools create failed.
        def answer(args, **kwargs):
            args = list(args)
            self.calls.append(args)
            if "--dry-run" in args:
                return subprocess.CompletedProcess(args, 0, stdout=MANIFEST + b"\n")
            if args[:2] == ["skopeo", "inspect"] and sum(call[:2] == ["skopeo", "inspect"] for call in self.calls) == 1:
                return subprocess.CompletedProcess(args, 1, stdout=b"", stderr=b"manifest unknown")
            return subprocess.CompletedProcess(args, 0, stdout=MANIFEST if args[0] == "skopeo" else "")
        with mock.patch.object(self.module.subprocess, "run", side_effect=answer), \
                mock.patch.object(self.module.time, "sleep"), mock.patch.object(self.module, "READ_DELAYS", (1, 2)):
            found = self.module.tag_index("ghcr.io/example/release:abc-aws-tiles", "ghcr.io/example/release@sha256:" + "a" * 64)
        self.assertEqual(found, DIGEST)
        creates = [call for call in self.calls if call[:4] == ["docker", "buildx", "imagetools", "create"]]
        self.assertEqual([("--dry-run" in call) for call in creates], [True, False])
        self.assertEqual({call[-1] for call in self.calls if call[0] == "skopeo"}, {f"docker://ghcr.io/example/release@{DIGEST}"})

    def test_both_pushes_read_their_delays_from_the_release_contract_alone(self) -> None:
        # One place (tools/release-build.contract.json registry.read_delays_seconds): release-push.sh and this push read
        # it, and neither writes a delay of its own.
        delays = json.loads((ROOT / "tools" / "release-build.contract.json").read_text(encoding="utf-8"))["registry"]["read_delays_seconds"]
        self.assertTrue(delays and all(isinstance(each, int) and each > 0 for each in delays))
        with mock.patch.dict(os.environ, {}, clear=False):
            os.environ.pop("RELEASE_PUSH_READ_DELAYS", None)
            self.assertEqual(load().READ_DELAYS, tuple(delays))
        script = (ROOT / "scripts" / "ci" / "release-push.sh").read_text(encoding="utf-8")
        self.assertIn('["registry"]["read_delays_seconds"]', script)
        self.assertIn('${RELEASE_PUSH_READ_DELAYS:-$contract_delays}', script)
        spelled = " ".join(str(each) for each in delays)
        for path in (ROOT / "scripts" / "ci" / "release-push.sh", ROOT / "scripts" / "deploy" / "aws-images-record.py"):
            self.assertNotIn(spelled, path.read_text(encoding="utf-8"), path.name)


if __name__ == "__main__":
    unittest.main()
