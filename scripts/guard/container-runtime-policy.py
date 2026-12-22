#!/usr/bin/env python3
"""container-runtime-policy.sh says what this judges; the rules are tools/conftest/compose/*.rego."""

from __future__ import annotations

import concurrent.futures
import pathlib
import re
import subprocess
import sys

GUARD_ROOT = pathlib.Path(__file__).resolve().parents[2]
POLICY = GUARD_ROOT / "tools" / "conftest" / "compose"
sys.path.insert(0, str(GUARD_ROOT / "scripts" / "ci"))
import compose_model  # noqa: E402  (the guard's own repository, also for a fixture root)

COMPOSE_KEY = re.compile(r"^[\"']?(?:services|include)[\"']?\s*:", re.MULTILINE)
SYNTAX = re.compile(r"\A(?:\s*#\s*\w+\s*=.*\n)*?\s*#\s*syntax\s*=\s*(\S+)", re.IGNORECASE)


def judge_compose(path: pathlib.Path, name: str) -> list[str]:
    source = compose_model.judge(POLICY, "compose_source", path)
    return source + compose_model.judge(POLICY, "compose", compose_model.write_model(name, compose_model.model([path])))


def judge_dockerfile(path: pathlib.Path, text: str) -> list[str]:
    # BuildKit's parser returns no directive, so the `# syntax=` frontend is read here.
    syntax = SYNTAX.match(text)
    return compose_model.judge(POLICY, "dockerfile", path, {"context": {"syntax": syntax and syntax[1]}},
                               parser="dockerfile")


def judge(root: pathlib.Path, name: str) -> list[str]:
    path, base = root / name, pathlib.PurePosixPath(name).name.lower()
    try:
        # <Dockerfile>.dockerignore is BuildKit's ignore file for that one Dockerfile, not a Dockerfile.
        if re.match(r"(?:dockerfile|containerfile)|.*\.dockerfile$", base) and not base.endswith(".dockerignore"):
            return judge_dockerfile(path, path.read_text(encoding="utf-8"))
        if base.endswith((".yml", ".yaml")) and COMPOSE_KEY.search(path.read_text(encoding="utf-8")):
            return judge_compose(path, name)
    except compose_model.ComposeError as error:
        return [str(error)]
    return []


def main() -> int:
    root = pathlib.Path(sys.argv[1]).resolve()
    listed = subprocess.run(["git", "-C", str(root), "ls-files", "-z"], check=True, capture_output=True).stdout
    names = [name for name in listed.decode("utf-8").split("\0") if name and (root / name).is_file()]
    compose_model.conftest_binary()
    compose_model.compose_binary()
    with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
        found = [(name, message) for name, messages in zip(names, pool.map(lambda name: judge(root, name), names),
                                                        strict=True)
                 for message in messages]
    for name, message in found:
        print(f"FAIL container-runtime-policy: {name}: {message}", file=sys.stderr)
    if not found:
        print("OK container-runtime-policy")
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
