"""The AWS images' push (scripts/deploy/aws-images-record.py push): GHCR's read-after-push lag is waited out.

GHCR answered a tag read a second after its push with "manifest unknown" (foundation-release-build 48643212632,
e3a551ed9, 2026-12-10) and skopeo's --retry-times does not retry that answer. The push's own digest (--digestfile) is
the first check, then the registry is read back by digest after release-push.sh's delays.
"""

from __future__ import annotations

import hashlib
import importlib.util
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

    def test_the_delays_are_release_push_s(self) -> None:
        script = (ROOT / "scripts" / "ci" / "release-push.sh").read_text(encoding="utf-8")
        self.assertIn('RELEASE_PUSH_READ_DELAYS:-1 2 4 8 16 32', script)
        self.assertEqual(self.module.READ_DELAYS, (1, 2, 4, 8, 16, 32))


if __name__ == "__main__":
    unittest.main()
