#!/usr/bin/env python3
"""Writes every copy of a version pin from tools/technology-versions.contract.json.

Each tool reads its version from its own file -- `.nvmrc`, a workflow's `node-version`, `rust-toolchain.toml`, a
Dockerfile's `FROM`, a `Cargo.toml`, a `requirements*.in`, an OpenTofu stack -- so those files are copies of the
contract, rewritten here the way a generated document is. `scripts/ci/verify_change.py generated` runs this and fails
when it changed a file, so a copy edited by hand cannot land: change the contract and run this.

It exits 1, writing nothing it cannot decide, on what no rewrite fixes: a database or cache image off the runtime
matrix, an area-local rust-toolchain file, a member crate stating its own rust-version, a requirement that is not
`==`, an OpenTofu provider with an exact version the contract does not list, and a verification image whose apt
packages differ from xtask's `apt_deps` or that restates the sccache pin.
"""

from __future__ import annotations

import argparse
import json
import pathlib
import re
import subprocess
import sys
from collections.abc import Callable

CONTRACT = "tools/technology-versions.contract.json"
DUCKDB_CONTRACT = "platforms/foundation-platform/contracts/lakehouse/duckdb-extensions.contract.json"
IMAGE_PINS = "tools/container-images.env"
VERIFY_DOCKERFILE = "tools/verify-image/Dockerfile"
XTASK_MAIN = "tools/xtask/src/main.rs"
SCCACHE_PINS = "tools/sccache.env"
# Local, CI, staging and production may differ in endpoints and capacity, not in the database or cache version.
CANONICAL_IMAGES = ("postgres:17-alpine@sha256:", "postgis/postgis:17-3.5", "valkey/valkey:8-alpine@sha256:")
DATABASE_IMAGE = re.compile(r"^\s*image: (postgres:|postgis/postgis:|redis:|valkey/valkey:).*$", re.M)
PACKAGE_JSON_ROOTS = ("products/gongzzang/", "platforms/foundation-platform/", "consoles/")


class Sync:
    def __init__(self, root: pathlib.Path) -> None:
        self.root = root
        self.contract = json.loads((root / CONTRACT).read_text(encoding="utf-8"))
        self.files = subprocess.run(
            ["git", "-C", str(root), "ls-files", "-z"], check=True, capture_output=True
        ).stdout.decode("utf-8").split("\0")
        self.problems: list[str] = []
        self.changed: list[str] = []

    def pin(self, section: str, key: str | None = None) -> str:
        value = self.contract[section] if key is None else self.contract[section][key]
        if not isinstance(value, str) or not value.strip():
            raise SystemExit(f"{CONTRACT}: {section}{'.' + key if key else ''} must be a non-empty string")
        return value

    def matching(self, accept: Callable[[pathlib.PurePosixPath], bool]) -> list[str]:
        return [name for name in self.files if name and accept(pathlib.PurePosixPath(name))]

    def rewrite(self, names: list[str], edit: Callable[[str, str], str]) -> None:
        for name in names:
            path = self.root / name
            try:
                text = path.read_text(encoding="utf-8")
            except (OSError, UnicodeDecodeError):
                continue
            new = edit(name, text)
            if new != text:
                path.write_text(new, encoding="utf-8", newline="")
                self.changed.append(name)

    def problem(self, message: str) -> None:
        self.problems.append(message)

    # --- the copies --------------------------------------------------------------------------------------------

    def javascript(self) -> None:
        pins = self.contract["manifest_exact_pins"]
        node, pnpm = self.pin("manifest_exact_pins", "node"), self.pin("manifest_exact_pins", "pnpm")
        self.rewrite(self.matching(lambda p: p.name == ".nvmrc"), lambda _, text: f"{node}\n")

        def manifest(_: str, text: str) -> str:
            for key in pins:
                value = self.pin("manifest_exact_pins", key)
                text = re.sub(rf'^(\s*"{re.escape(key)}":\s*")(?!catalog:)[^"]*(")', rf"\g<1>{value}\g<2>", text, flags=re.M)
            return text

        self.rewrite(
            self.matching(lambda p: p.name == "package.json" and str(p).startswith(PACKAGE_JSON_ROOTS)), manifest
        )
        # A pnpm workspace's catalog (the versions its members' package.json name as `catalog:`) and the overrides that
        # name a pinned package whole, both quoted as JSON.
        self.rewrite(
            self.matching(lambda p: p.name == "pnpm-workspace.yaml"),
            lambda name, text: re.sub(r"^(?:catalog|overrides):\n(?:[ \t]+.*\n)*", lambda block: manifest(name, block[0]), text, flags=re.M),
        )

        def workflow(_: str, text: str) -> str:
            text = re.sub(r'^(\s*node-version:\s*).*$', rf'\g<1>"{node}"', text, flags=re.M)
            # The pnpm pin's other copies: pnpm/action-setup's `version:`.
            return re.sub(
                r"(uses: pnpm/action-setup@[^\n]*\n(?:[^\n]*\n){0,2}?\s*version:\s*)\S+", rf"\g<1>{pnpm}", text
            )

        self.rewrite(self.matching(lambda p: str(p.parent) == ".github/workflows" and p.suffix in {".yml", ".yaml"}),
                     workflow)
        self.rewrite(
            self.matching(lambda p: str(p) != "scripts/catalog/test_sync_technology_versions.py"),
            lambda _, text: re.sub(r"corepack prepare pnpm@[0-9][^\s\"'`]*", f"corepack prepare pnpm@{pnpm}", text)
            if "corepack prepare pnpm@" in text else text,
        )

    def rust(self) -> None:
        rust = self.pin("rust_toolchain")
        self.rewrite(
            [name for name in self.files if name == "rust-toolchain.toml"],
            lambda _, text: re.sub(r'^(channel\s*=\s*")[^"]*(")', rf"\g<1>{rust}\g<2>", text, flags=re.M),
        )
        # rustup prefers the closest toolchain file, so an area-local one would shadow the root pin.
        for name in self.matching(lambda p: p.name in {"rust-toolchain", "rust-toolchain.toml"} and len(p.parts) > 1):
            self.problem(f"{name}: an area-local toolchain file shadows the root rust-toolchain.toml")
        # Docker builders cannot COPY the root toolchain file, so their base tag carries the pin.
        self.rewrite(
            self.matching(lambda p: p.name.startswith("Dockerfile")),
            lambda _, text: re.sub(r"(FROM rust:)[0-9][^-\s]*-", rf"\g<1>{rust}-", text),
        )
        requirements = self.contract.get("cargo_version_requirements", {})

        def manifest(name: str, text: str) -> str:
            workspace = re.search(r"^\[workspace\]", text, re.M) is not None
            if not workspace and re.search(r'^\s*rust-version\s*=\s*"[^"]*"', text, re.M):
                self.problem(f"{name}: a member crate inherits with rust-version.workspace = true")
            if workspace:
                text = re.sub(r'^(\s*rust-version\s*=\s*")[^"]*(")', rf"\g<1>{rust}\g<2>", text, flags=re.M)
            # Crates several workspaces share: each root writes the requirement once, members inherit it.
            for crate in requirements:
                wanted = self.pin("cargo_version_requirements", crate)
                text = re.sub(rf'^(\s*{re.escape(crate)}\s*=\s*")[^"]*(")', rf"\g<1>{wanted}\g<2>", text, flags=re.M)
                text = re.sub(rf'^(\s*{re.escape(crate)}\s*=\s*\{{[^}}\n]*\bversion\s*=\s*")[^"]*(")',
                              rf"\g<1>{wanted}\g<2>", text, flags=re.M)
            return text

        self.rewrite(self.matching(lambda p: p.name == "Cargo.toml"), manifest)

    def python(self) -> None:
        pins = dict(self.contract.get("python_requirement_pins", {}))
        # The probes' DuckDB is the engine the release's extension files are built for.
        pins["duckdb"] = json.loads((self.root / DUCKDB_CONTRACT).read_text(encoding="utf-8"))["duckdb_version"].removeprefix("v")

        def requirements(name: str, text: str) -> str:
            for package, version in pins.items():
                line = re.compile(rf"^(\s*{re.escape(package)}(?:\s*\[[^]]*\])?\s*)(==|>=|<=|~=|!=|$)([^\s;#]*)",
                                  re.M | re.I)
                for match in line.finditer(text):
                    if match[2] != "==":
                        self.problem(f"{name}: {package} must be pinned =={version}")
                text = line.sub(lambda m, version=version: f"{m[1]}=={version}" if m[2] == "==" else m[0], text)
            return text

        self.rewrite(self.matching(lambda p: p.name.startswith("requirements") and p.suffix == ".in"), requirements)

    def opentofu(self) -> None:
        pins = self.contract.get("opentofu_provider_pins", {})
        entry = re.compile(r'(source\s*=\s*"(?P<source>[^"]+)"\s*\n\s*version\s*=\s*")(?P<version>\d+\.\d+\.\d+)(")')

        def stack(name: str, text: str) -> str:
            def pinned(match: re.Match[str]) -> str:
                if match["source"] not in pins:
                    self.problem(f"{name}: {match['source']} {match['version']} is not in {CONTRACT} opentofu_provider_pins")
                    return match[0]
                return f"{match[1]}{pins[match['source']]}{match[4]}"
            return entry.sub(pinned, text)

        self.rewrite(self.matching(lambda p: p.suffix == ".tf"), stack)

    def verification_image(self) -> None:
        """The verification image layers onto the harness's toolchain: its `FROM`s are tools/container-images.env's
        RUST_TOOLCHAIN_IMAGE and NODE_VERIFY_IMAGE (a build argument is a reference the runtime policy cannot read)."""
        if not (self.root / VERIFY_DOCKERFILE).is_file() or not (self.root / IMAGE_PINS).is_file():
            return
        env = dict(line.split("=", 1) for line in (self.root / IMAGE_PINS).read_text(encoding="utf-8").splitlines()
                   if "=" in line and not line.lstrip().startswith("#"))
        rust_image, node_image = env.get("RUST_TOOLCHAIN_IMAGE", ""), env.get("NODE_VERIFY_IMAGE", "")
        if not rust_image.startswith(f"rust:{self.pin('rust_toolchain')}-"):
            self.problem(f"{IMAGE_PINS}: RUST_TOOLCHAIN_IMAGE must be a rust:{self.pin('rust_toolchain')}- image")

        def dockerfile(_: str, text: str) -> str:
            text = re.sub(r"^FROM\s+rust:\S+", f"FROM {rust_image}", text, count=1, flags=re.M) if rust_image else text
            return re.sub(r"^FROM\s+node:\S+", f"FROM {node_image}", text, count=1, flags=re.M) if node_image else text

        self.rewrite([VERIFY_DOCKERFILE], dockerfile)
        # The image is also the data host's test image, so it installs exactly the packages CI does.
        if not (self.root / XTASK_MAIN).is_file():
            return
        text = (self.root / VERIFY_DOCKERFILE).read_text(encoding="utf-8")
        xtask = (self.root / XTASK_MAIN).read_text(encoding="utf-8")
        wanted = {word for block in re.findall(r"apt_deps:\s*&\[(.*?)\]", xtask, re.S) for word in re.findall(r'"([^"]+)"', block)}
        installed: set[str] = set()
        installs = 0
        for line in re.sub(r"\\\r?\n", " ", text).splitlines():
            for command in re.split(r"&&|;", line):
                words = command.split()
                if "apt-get" in words and "install" in words:
                    installs += 1
                    installed.update(w for w in words[words.index("install") + 1:] if not w.startswith("-"))
        if installs != 1:
            self.problem(f"{VERIFY_DOCKERFILE}: expected one apt-get install, found {installs}")
        if installed != wanted:
            self.problem(f"{VERIFY_DOCKERFILE}: apt packages differ from xtask apt_deps: missing "
                         f"{sorted(wanted - installed)}, not in xtask {sorted(installed - wanted)}")
        sccache = self.root / SCCACHE_PINS
        for line in sccache.read_text(encoding="utf-8").splitlines() if sccache.is_file() else []:
            value = line.split("=", 1)[1].strip() if "=" in line and not line.lstrip().startswith("#") else ""
            if value and value in text:
                self.problem(f"{VERIFY_DOCKERFILE}: restates {line.split('=', 1)[0]} from {SCCACHE_PINS} "
                             "instead of fetching it through fetch_pinned.py")

    def database_images(self) -> None:
        def compose(name: pathlib.PurePosixPath) -> bool:
            return ("compose" in name.name and name.suffix in {".yml", ".yaml"}) or name.name.startswith("Dockerfile") or (
                str(name.parent) == ".github/workflows" and name.suffix in {".yml", ".yaml"})

        for name in self.matching(compose):
            text = (self.root / name).read_text(encoding="utf-8", errors="replace")
            for match in DATABASE_IMAGE.finditer(text):
                if not any(image in match[0] for image in CANONICAL_IMAGES):
                    self.problem(f"{name}: a database or cache image off the runtime matrix: {match[0].strip()}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", type=pathlib.Path, default=pathlib.Path(__file__).resolve().parents[2])
    sync = Sync(parser.parse_args().root.resolve())
    for step in (sync.javascript, sync.rust, sync.python, sync.opentofu, sync.verification_image, sync.database_images):
        step()
    for name in sync.changed:
        print(f"sync-technology-versions: wrote {name}")
    for problem in sync.problems:
        print(f"FAIL technology-versions: {problem}", file=sys.stderr)
    return 1 if sync.problems else 0


if __name__ == "__main__":
    raise SystemExit(main())
