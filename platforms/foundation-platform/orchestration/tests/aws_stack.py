"""The AWS stacks (infra/aws-base and infra/aws) and the AWS Dagster instance as their parsers read them, for the tests
that hold their rules.

Parsed by the pinned conftest (aqua.yaml), whose hcl2 parser is hcl2json:
a block is the parser's block and an attribute its value. A value that is an expression is the parser's
source text of that expression; `references` reads from it the objects it names, by HCL's traversal
grammar (`aws_iam_role.dagster.arn`, `local.dagster_password`, `var.dagster_image`). No test reads the
files' layout: alignment, line breaks and block order do not change what they see.
"""

from __future__ import annotations

import functools
import json
import pathlib
import re
import subprocess
import sys

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
ROOT = PLATFORM.parents[1]
STACK = PLATFORM / "infra" / "aws"
BASE = PLATFORM / "infra" / "aws-base"
CONTRACT = PLATFORM / "config" / "aws-platform.contract.json"
INSTANCE = PLATFORM / "orchestration" / "deploy" / "dagster.yaml"
# A traversal: a root name, then `.name` or `[index]` steps (hclsyntax.ScopeTraversalExpr).
TRAVERSAL = re.compile(r"(?<![\w.])((?:data\.)?[a-z_][a-z0-9_]*(?:\.[a-z_][a-z0-9_]*|\[[0-9]+\])+)")


def _parse(parser: str, paths: list[pathlib.Path]) -> list[dict]:
    # `exec`, never `install`: the suites run side by side, and two installs into an empty cache race for one link.
    result = subprocess.run(
        [sys.executable, "-I", "-B", str(ROOT / "scripts" / "ci" / "aqua.py"), "exec", "--", "conftest",
         "parse", "--parser", parser, "--combine", *[path.relative_to(ROOT).as_posix() for path in paths]],
        cwd=ROOT, check=True, stdout=subprocess.PIPE, text=True, encoding="utf-8")
    return json.loads(result.stdout)


@functools.cache
def stack(directory: pathlib.Path | None = None) -> dict:
    """The blocks of a stack's files (`files_of`); with no directory, the platform's two, the base and what stands on it, as
    one: what the second finds by name (`data.<type>.<name>`) is the base's resource of that address, so who names a
    resource is seen across the two."""
    if directory:
        return files_of(sorted(directory.glob("*.tf")))
    base, own = files_of(sorted(BASE.glob("*.tf"))), files_of(sorted(STACK.glob("*.tf")))
    looked_up = [f"{type_}.{name}" for type_, named in own["data"].items() for name in named if name in base["resource"].get(type_, {})]
    text = json.dumps(own)
    for address in looked_up:
        text = re.sub(rf"\bdata\.{re.escape(address)}\b", address, text)
    own = json.loads(text)
    for address in looked_up:
        type_, name = address.split(".")
        del own["data"][type_][name]
    merged = {kind: {} for kind in base if kind != "terraform"} | {"terraform": base["terraform"] + own["terraform"]}
    for part in (base, own):
        for kind in ("resource", "data", "ephemeral"):
            for type_, named in part[kind].items():
                merged[kind].setdefault(type_, {}).update(named)
        for kind in ("variable", "output", "module", "locals", "provider"):
            merged[kind].update(part[kind])
    return merged


def files_of(paths: list[pathlib.Path]) -> dict:
    """Every block of the files by kind:
    resource, data and ephemeral as {type: {name: body}}, variable, output and module as {name: body}, locals as
    {name: value}, terraform as its blocks and provider as {name: [body]}."""
    merged: dict = {"resource": {}, "data": {}, "ephemeral": {}, "variable": {}, "output": {}, "module": {}, "locals": {},
                    "terraform": [], "provider": {}}
    for entry in _parse("hcl2", paths):
        contents = entry["contents"]
        for kind in ("resource", "data", "ephemeral"):
            for type_, named in contents.get(kind, {}).items():
                for name, bodies in named.items():
                    [body] = bodies
                    merged[kind].setdefault(type_, {})[name] = body
        for kind in ("variable", "output", "module"):
            for name, bodies in contents.get(kind, {}).items():
                [body] = bodies
                merged[kind][name] = body
        for block in contents.get("locals", []):
            merged["locals"].update(block)
        merged["terraform"].extend(contents.get("terraform", []))
        for name, bodies in contents.get("provider", {}).items():
            merged["provider"].setdefault(name, []).extend(bodies)
    return merged


@functools.cache
def yaml_file(path: pathlib.Path) -> dict:
    """A YAML file of the platform tree as the parser reads it."""
    [entry] = _parse("yaml", [path])
    return entry["contents"]


def instance() -> dict:
    """orchestration/deploy/dagster.yaml as YAML."""
    return yaml_file(INSTANCE)


def contract() -> dict:
    """The platform contract, its lanes with those the dataset folders make, as the aws stack joins them (collect.tf)."""
    platform = json.loads(CONTRACT.read_text(encoding="utf-8"))
    platform["collect"]["lanes"].update(json.loads((CONTRACT.parent / "dataset-folders.v1.json").read_text(encoding="utf-8"))["lanes"])
    return platform


def blocks(directory: pathlib.Path | None = None) -> list[tuple[str, dict]]:
    """(address, body) of every resource, data and ephemeral block and every local, e.g.
    ("aws_iam_role.dagster", {...}), ("data.aws_iam_policy_document.dagster", {...}), ("local.dagster_secrets", [...])."""
    found = []
    for kind, prefix in (("resource", ""), ("data", "data."), ("ephemeral", "ephemeral.")):
        for type_, named in stack(directory)[kind].items():
            found.extend((f"{prefix}{type_}.{name}", body) for name, body in named.items())
    found.extend((f"local.{name}", value) for name, value in stack(directory)["locals"].items())
    return found


def body(address: str, directory: pathlib.Path | None = None):
    return dict(blocks(directory))[address]


def expressions(value) -> list[str]:
    """The source text of every expression in a value, in the order the parser gives them."""
    if isinstance(value, dict):
        return [text for item in value.values() for text in expressions(item)]
    if isinstance(value, list):
        return [text for item in value for text in expressions(item)]
    if isinstance(value, str) and "${" in value:
        return [value]
    return []


def references(value) -> list[str]:
    """Every traversal the expressions of a value name, in order: `aws_iam_role.dagster.arn`."""
    return [match for text in expressions(value) for match in TRAVERSAL.findall(_without_strings(text))]


def _without_strings(text: str) -> str:
    """The expression text with its quoted literals blanked, so a word inside a string is no traversal;
    an interpolation inside a literal (`"${x.y}"`) stays."""
    out, index, depth = [], 0, 0
    inside = False
    while index < len(text):
        character = text[index]
        if inside and text.startswith("${", index):
            depth += 1
            out.append(" ")
            index += 2
            inside = False
            continue
        if not inside and depth and character == "}":
            depth -= 1
            inside = True
            out.append(" ")
            index += 1
            continue
        if character == '"' and (index == 0 or text[index - 1] != "\\"):
            inside = not inside
            out.append(" ")
        else:
            out.append(" " if inside else character)
        index += 1
    return "".join(out)


def of_a_contract(local: object, directory: pathlib.Path) -> object | None:
    """What a local reads of a contract file, `jsondecode(file("${path.module}/<file>")).x.y`; `None` for any other local."""
    read = re.fullmatch(r'\$\{jsondecode\(file\("\$\{path\.module\}/([^"]+)"\)\)((?:\.\w+)+)\}', local) if isinstance(local, str) else None
    if read is None:
        return None
    node = json.loads((directory / read[1]).read_text(encoding="utf-8"))
    for key in read[2].split(".")[1:]:
        node = node[key]
    return node


def statements(policy_document: str, directory: pathlib.Path | None = None) -> dict[str, dict]:
    """The statements of a policy document data block, by sid."""
    return {statement.get("sid", ""): statement for statement in body(policy_document, directory)["statement"]}


def naming(prefix: str) -> list[str]:
    """The addresses of every block whose expressions name a traversal that starts with `prefix`."""
    return [address for address, value in blocks()
            if any(reference == prefix or reference.startswith(prefix + ".") or reference.startswith(prefix + "[")
                   for reference in references(value))]


def reaching(prefix: str) -> set[str]:
    """Every address that names `prefix` itself or through locals that do (a local that names it, a block
    that names that local, and so on): what can carry the value, however many locals it passes through."""
    found, frontier = set(), [prefix]
    while frontier:
        for address in naming(frontier.pop()):
            if address not in found:
                found.add(address)
                if address.startswith("local."):
                    frontier.append(address)
    return found
