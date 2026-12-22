"""sync-technology-versions.py on a fixture repository: it rewrites every copy of a pin and refuses what it cannot."""

from __future__ import annotations

import importlib.util
import json
import pathlib
import subprocess
import tempfile
import textwrap
import unittest

SCRIPT = pathlib.Path(__file__).resolve().parent / "sync-technology-versions.py"
# The script's name has dashes, so it is loaded by path.
SPEC = importlib.util.spec_from_file_location("sync_technology_versions", SCRIPT)
assert SPEC and SPEC.loader
SYNC = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(SYNC)
SYNC.DUCKDB_CONTRACT = "tools/duckdb.contract.json"
CONTRACT = {
    "rust_toolchain": "1.99.1",
    "opentofu_provider_pins": {"hashicorp/aws": "6.72.0"},
    "cargo_version_requirements": {"utoipa": "5"},
    "python_requirement_pins": {"dagster": "1.13.27"},
    "manifest_exact_pins": {"node": "24.20.0", "pnpm": "12.21.0", "next": "16.4.6"},
}
# Every copy one version behind the contract.
STALE = {
    "tools/duckdb.contract.json": '{"duckdb_version": "v1.5.0"}\n',
    "products/gongzzang/.nvmrc": "22.0.0\n",
    "products/gongzzang/package.json": '{\n  "dependencies": {\n    "next": "16.0.0"\n  }\n}\n',
    "products/gongzzang/workers/package.json": '{\n  "dependencies": {\n    "next": "catalog:"\n  }\n}\n',
    "products/gongzzang/workers/pnpm-workspace.yaml": 'catalog:\n  "next": "16.0.0"\n\noverrides:\n  "next": "15.0.0"\n  "next@>=1.0.0 <2.0.0": "^1.2.2"\n',
    ".github/workflows/ci.yml": textwrap.dedent("""\
        jobs:
          web:
            steps:
              - uses: pnpm/action-setup@1111111111111111111111111111111111111111
                with:
                  version: 11.0.0
              - uses: actions/setup-node@1111111111111111111111111111111111111111
                with:
                  node-version: "22.0.0"
              - run: corepack prepare pnpm@11.0.0 --activate
        """),
    "rust-toolchain.toml": '[toolchain]\nchannel = "1.98.0"\n',
    "Cargo.toml": '[workspace]\n\n[workspace.package]\nrust-version = "1.98.0"\n\n[workspace.dependencies]\nutoipa = { version = "4", features = ["axum"] }\n',
    "services/api/Dockerfile": "FROM rust:1.98.0-bookworm AS build\n",
    "probes/requirements.in": "dagster==1.13.0\nduckdb==1.4.0  # the engine\n",
    "infra/main.tf": 'terraform {\n  required_providers {\n    aws = {\n      source  = "hashicorp/aws"\n      version = "6.0.0"\n    }\n  }\n}\n',
}
CURRENT = {
    "products/gongzzang/.nvmrc": "24.20.0\n",
    "products/gongzzang/package.json": '{\n  "dependencies": {\n    "next": "16.4.6"\n  }\n}\n',
    "products/gongzzang/workers/package.json": STALE["products/gongzzang/workers/package.json"],
    "products/gongzzang/workers/pnpm-workspace.yaml": 'catalog:\n  "next": "16.4.6"\n\noverrides:\n  "next": "16.4.6"\n  "next@>=1.0.0 <2.0.0": "^1.2.2"\n',
    ".github/workflows/ci.yml": STALE[".github/workflows/ci.yml"].replace("version: 11.0.0", "version: 12.21.0")
    .replace('"22.0.0"', '"24.20.0"').replace("pnpm@11.0.0", "pnpm@12.21.0"),
    "rust-toolchain.toml": '[toolchain]\nchannel = "1.99.1"\n',
    "Cargo.toml": STALE["Cargo.toml"].replace('"1.98.0"', '"1.99.1"').replace('version = "4"', 'version = "5"'),
    "services/api/Dockerfile": "FROM rust:1.99.1-bookworm AS build\n",
    "probes/requirements.in": "dagster==1.13.27\nduckdb==1.5.0  # the engine\n",
    "infra/main.tf": STALE["infra/main.tf"].replace("6.0.0", "6.72.0"),
}


class SyncTechnologyVersionsTest(unittest.TestCase):
    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = pathlib.Path(temporary.name)
        self.write({"tools/technology-versions.contract.json": json.dumps(CONTRACT), **STALE})

    def write(self, files: dict[str, str]) -> None:
        for name, text in files.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8", newline="")
        subprocess.run(["git", "init", "-q", str(self.root)], check=True)
        subprocess.run(["git", "-C", str(self.root), "add", "-A"], check=True)

    def sync(self):  # noqa: ANN201 - the script's Sync
        sync = SYNC.Sync(self.root)
        for step in (sync.javascript, sync.rust, sync.python, sync.opentofu, sync.verification_image, sync.database_images):
            step()
        return sync

    def test_every_stale_copy_is_rewritten_from_the_contract_and_a_second_run_changes_nothing(self) -> None:
        sync = self.sync()
        self.assertEqual(sync.problems, [])
        for name, text in CURRENT.items():
            self.assertEqual((self.root / name).read_text(encoding="utf-8"), text, name)
        self.assertEqual(self.sync().changed, [])

    def test_what_no_rewrite_fixes_is_refused(self) -> None:
        self.write({
            "platforms/x/rust-toolchain.toml": '[toolchain]\nchannel = "1.99.1"\n',
            "crates/member/Cargo.toml": '[package]\nrust-version = "1.99.1"\n',
            "probes/requirements-other.in": "dagster>=1.13\n",
            "infra/other.tf": 'source  = "example/unlisted"\n      version = "1.0.0"\n',
            "compose.yml": "services:\n  cache:\n    image: redis:7\n",
        })
        problems = "\n".join(self.sync().problems)
        for expected in ("shadows the root rust-toolchain.toml", "member crate inherits", "dagster must be pinned",
                         "example/unlisted 1.0.0 is not in", "redis:7"):
            self.assertIn(expected, problems)


if __name__ == "__main__":
    unittest.main()
