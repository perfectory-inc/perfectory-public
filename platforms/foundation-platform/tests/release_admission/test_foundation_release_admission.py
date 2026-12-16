"""The release's images and their build arguments come from one definition (root ADR-0276 §2, ADR-0137).

scripts/deploy/foundation-release-admission.py is what foundation-release-build.py and aws-images-build.py build
from: each image's Dockerfile and context, and its job count from tools/release-build.contract.json.
"""

import importlib.util
import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[4]
PLATFORM = ROOT / "platforms" / "foundation-platform"
SCRIPT = ROOT / "scripts/deploy/foundation-release-admission.py"


class ReleaseImagesTests(unittest.TestCase):
    def setUp(self):
        spec = importlib.util.spec_from_file_location("release_images", SCRIPT)
        self.module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(self.module)

    def test_every_release_image_is_built_from_a_dockerfile_in_the_tree(self):
        for name, dockerfile, context in self.module.RELEASE_IMAGES:
            with self.subTest(name=name):
                self.assertTrue((PLATFORM / dockerfile).is_file(), dockerfile)
                self.assertTrue((PLATFORM / context).is_dir(), context)

    def test_each_image_s_job_count_is_the_build_contract_s(self):
        builders = json.loads(self.module.BUILD_CONTRACT.read_text(encoding="utf-8"))["builders"]
        self.assertEqual(self.module.build_args(), {
            "publisher": {"CARGO_BUILD_JOBS": builders["publisher"]["cargo_build_jobs"]},
            "tippecanoe": {"MAKE_JOBS": builders["tippecanoe"]["make_jobs"]},
        })
        # Every image the release builds has its own builder entry (ADR-0137).
        self.assertLessEqual({name for name, _, _ in self.module.RELEASE_IMAGES}, set(self.module.build_args()))

    def test_a_malformed_build_contract_is_refused(self):
        for builders in ({"publisher": {"cargo_build_jobs": 0}, "tippecanoe": {"make_jobs": 2}},
                         {"publisher": {"cargo_build_jobs": True}, "tippecanoe": {"make_jobs": 2}},
                         {"publisher": {"cargo_build_jobs": "2"}, "tippecanoe": {"make_jobs": 2}},
                         {"publisher": {"cargo_build_jobs": 2}}):
            with self.subTest(builders=builders), tempfile.TemporaryDirectory() as temporary:
                contract = Path(temporary) / "release-build.contract.json"
                contract.write_text(json.dumps({"builders": builders}), encoding="utf-8")
                with mock.patch.object(self.module, "BUILD_CONTRACT", contract):
                    with self.assertRaisesRegex(ValueError, "release build contract|must"):
                        self.module.build_args()

    def test_a_release_id_is_a_full_lowercase_commit(self):
        self.module.require_sha("0123456789abcdef0123456789abcdef01234567")
        for value in ("0123456789ABCDEF0123456789ABCDEF01234567", "0123456", "main", "0" * 41):
            with self.subTest(value=value), self.assertRaises(ValueError):
                self.module.require_sha(value)


if __name__ == "__main__":
    unittest.main()
