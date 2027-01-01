"""What a Rust build of the Foundation workspace reads, and nothing else: scripts/deploy/images.py names the image by these
files and lays them out as the build's context, so a change to another program's code builds no image again, and a file
left out of the name is a file the compiler does not find.

Of the workspace: the crates the programs depend on, the files those compile in (`include_str!`, `sqlx::migrate!`, what a
build script declares with `rerun-if-changed`), every crate's manifest and the lock, which cargo reads to build any one. The
other crates stand there empty."""

from __future__ import annotations

import functools
import pathlib
import posixpath
import re
import shutil
import sys
import tomllib
from typing import Callable

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import inputs  # noqa: E402

WORKSPACE = "platforms/foundation-platform"
DATASETS = f"{WORKSPACE}/datasets"
EMBEDDED = re.compile(r'\b(include_str|include_bytes|include|migrate)!\s*\(\s*"([^"]+)"')
DECLARED = re.compile(r'cargo:+rerun-if-changed=([^"]+)"')
CONSTANT = re.compile(r'\bconst (\w+): &str = "([^"]*)";')
# Compiled by `cargo test` alone.
TESTS = re.compile(r"(^|/)(tests?\.rs|[^/]*_tests\.rs)$|/(tests|benches|examples)/")
TEST_ITEM = re.compile(r"^(?P<indent>[ \t]*)#\[cfg\(test\)\]\n(?:.*;\n|(?:(?!(?P=indent)\}).*\n)*(?P=indent)\}.*\n)", re.M)
# Where cargo looks for what a crate builds, in a crate none of the programs needs.
TARGETS = ("src/lib.rs", "src/main.rs", "src/bin/*.rs", "build.rs")


def read(path: str) -> str:
    return (inputs.ROOT / path).read_text(encoding="utf-8")


@functools.cache
def crates(root: pathlib.Path) -> dict[str, dict]:
    """{its folder: the manifest} of every crate of the workspace."""
    members = tomllib.loads(read(f"{WORKSPACE}/Cargo.toml"))["workspace"]["members"]
    return {(folder := f"{WORKSPACE}/{member}"): tomllib.loads(read(f"{folder}/Cargo.toml")) for member in members}


def needed(programs: list[str]) -> list[str]:
    """The folders of the crates `programs`, the packages of a build, are built from: a crate's own tests' are not."""
    manifests, shared = crates(inputs.ROOT), tomllib.loads(read(f"{WORKSPACE}/Cargo.toml"))["workspace"]["dependencies"]
    named = {manifest["package"]["name"]: folder for folder, manifest in manifests.items()}
    left, found = [named[program] for program in programs], set()
    while left:
        folder = left.pop()
        if folder in found:
            continue
        found.add(folder)
        manifest = manifests[folder]
        for table in (manifest, *manifest.get("target", {}).values()):
            for name, dependency in {**table.get("dependencies", {}), **table.get("build-dependencies", {})}.items():
                if not isinstance(dependency, dict):
                    continue
                at, where = (WORKSPACE, shared[name]) if dependency.get("workspace") else (folder, dependency)
                if isinstance(where, dict) and "path" in where:
                    left.append(posixpath.normpath(f"{at}/{where['path']}"))
    return sorted(found)


def embedded(folder: str) -> set[str]:
    """The files and folders outside its own that the crate of `folder` compiles in."""
    found = set()
    for path in inputs.files_under(folder, inputs.ROOT):
        if not path.endswith(".rs") or TESTS.search(path):
            continue
        text = TEST_ITEM.sub("", read(path))
        for macro, name in EMBEDDED.findall(text):
            found.add(posixpath.normpath(f"{folder if macro == 'migrate' else posixpath.dirname(path)}/{name}"))
        if path == f"{folder}/build.rs":
            constants = dict(CONSTANT.findall(text))
            found |= {posixpath.normpath(f"{folder}/{name.format_map(constants)}") for name in DECLARED.findall(text)}
    if DATASETS in found:
        # A dataset's own file names the other files its statements are made with, from the platform's folder.
        for path in inputs.files_under(f"{DATASETS}/**/dataset.yaml", inputs.ROOT):
            words = {line.split()[-1] for line in read(path).splitlines() if line.strip() and not line.lstrip().startswith("#")}
            found |= {f"{WORKSPACE}/{word}" for word in words if re.fullmatch(r"[\w./-]+/[\w.-]+\.(sql|json)", word)}
    return {path for path in found if not path.startswith(f"{folder}/")}


def read_by(programs: list[str]) -> set[str]:
    """The repository paths a build of `programs` reads."""
    folders = needed(programs)
    manifests = {f"{folder}/Cargo.toml" for folder in crates(inputs.ROOT)}
    return {f"{WORKSPACE}/Cargo.toml", f"{WORKSPACE}/Cargo.lock", *manifests, *folders}.union(*map(embedded, folders))


def lay_out(programs: list[str], out: pathlib.Path, left_out: Callable[[str], bool]) -> None:
    """`out` as the folder that build starts from: each file of `read_by` but those `left_out`, and of every other crate
    the files cargo knows it by, empty."""
    shutil.rmtree(out, ignore_errors=True)
    for path in {each for name in read_by(programs) for each in inputs.files_under(name, inputs.ROOT)}:
        if not left_out(path):
            to = out / posixpath.relpath(path, WORKSPACE)
            to.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(inputs.ROOT / path, to)
    for folder in sorted({*crates(inputs.ROOT)} - {*needed(programs)}):
        for path in {each for glob in TARGETS for each in inputs.files_under(f"{folder}/{glob}", inputs.ROOT)}:
            to = out / posixpath.relpath(path, WORKSPACE)
            to.parent.mkdir(parents=True, exist_ok=True)
            to.write_text("" if path.endswith("lib.rs") else "fn main() {}\n", encoding="utf-8")
