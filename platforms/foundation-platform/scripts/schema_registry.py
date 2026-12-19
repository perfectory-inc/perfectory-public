#!/usr/bin/env python3
"""The schema registry's checker and its can-i-deploy (root ADR-0336).

`contracts/schema-registry/registry.json` lists each published subject, its one current revision (a JSON
Schema 2020-12 file under `<subject>/<major>/<revision>.schema.json`) and its consumers' pacts.
`check` holds the registry to its rules; `can_i_deploy` answers whether a deployed consumer reads a
subject's major.

One revision (root ADR-0336, 2026-12-15 addendum: the best version is the first, nothing keeps an
older one beside it). A subject keeps only the schema its producer writes; a change replaces it
under the next revision number, as standard schema evolution does. A change within the major
must be FULL compatible with the one it replaces (`check --base`): an optional field added leaves
stored documents as they are, and readers take a missing field as empty. A rename or a removal is
not compatible, so it is a new major, which the bake writes as a whole generation. The strings
documents were served under before the registry stay readable as the revision's `aliases`.

Compatibility. A subject's mode is FULL_TRANSITIVE: a revision is readable by a reader of the
revision it replaced, and reads every document it wrote. "Readable" is the reader of a
JSON document that ignores members it does not declare, as every consumer here does (zod strips,
serde and the Worker ignore): a writer may add an optional field, never a required one, never change
a type, narrow an enum a reader holds closed (`x-open-enum`), or drop a field a reader requires.
Karapace's checker (ghcr.io/aiven-open/karapace:6.2.0, run offline) was tried first and
does not fit: it models a schema without `additionalProperties` as accepting any value under any
undeclared name, so adding an optional property is incompatible in one direction under an open
content model and in the other under a closed one, and FULL refuses the one change the ADR exists
to allow (revision 1 to 2 of the public auction subject, measured 2026-10-29); it also reports a
widened closed enum as forward compatible, which a z.enum reader refuses. So the rule is this small
checker over the keyword subset the registry admits (`ALLOWED_KEYWORDS`); any other keyword is
refused rather than ignored.

Run `python3 scripts/schema_registry.py check [--base <ref>]` from the platform directory or name it
with `--platform`; with a base, a subject's schema is replaced only by the next
revision, FULL compatible within its major, its strings still readable, and never by a legacy one. `generate` writes `HOST_SCHEMAS`, the Rust
constants of the host lanes' subjects (the parcel and building documents and the building pages),
which the publisher compiles in and `check` holds to the registry, as the web's generated zod
schemas are held (apps/web/codegen/gen-schemas.mjs).
"""
from __future__ import annotations

import argparse
import json
import pathlib
import re
import subprocess
import sys
from typing import Any

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "orchestration" / "redaction"))
from redact import redact  # noqa: E402

PLATFORM = pathlib.Path(__file__).resolve().parents[1]
REGISTRY = pathlib.Path("contracts/schema-registry")
COMPATIBILITY_MODES = ("FULL_TRANSITIVE",)
ALLOWED_KEYWORDS = frozenset({
    "$schema", "$comment", "title", "description",
    "type", "properties", "required", "items", "enum", "pattern", "x-open-enum",
})
TYPES = frozenset({"object", "array", "string", "integer", "number", "boolean", "null"})
# The host lanes (a `<lane>_by_pnu_gateway` block of the connection contract), whose documents the
# publisher's Rust types write: their subjects' strings are compiled in from this file.
HOST_LANES = ("parcel", "building")
HOST_SCHEMAS = pathlib.Path("crates/publisher/foundation-publisher-core/src/host_document_schemas.rs")
PATH = re.compile(r"^[a-z_][a-z0-9_]*(\[\])?(\.[a-z_][a-z0-9_]*(\[\])?)*$")
# A decision is named by its id: the root ADR-NNNN or a frozen area sequence (GZ-ADR-NNNN, FP-ADR-NNNN ...).
DECISION_ID = re.compile(r"(?:[A-Z]+-)?ADR-\d{4}")
# Files that may spell a registered subject's wire string: the registry, the records it was
# translated from, generated code, tests, documents. Anywhere else it is a hand-written version list.
WIRE_STRING_ALLOWED = (
    ":(exclude)platforms/foundation-platform/contracts/schema-registry/**",
    # The registry's subjects are declared in their lanes' definitions (root ADR-0418).
    ":(exclude)platforms/foundation-platform/definitions/**",
    ":(exclude)platforms/foundation-platform/platform/definitions/**",
    ":(exclude)platforms/foundation-platform/datasets/**",
    ":(exclude)platforms/foundation-platform/contracts/by-pnu-documents/**",
    ":(exclude)*.generated.ts",
    ":(exclude)platforms/foundation-platform/crates/publisher/foundation-publisher-core/src/host_document_schemas.rs",
    ":(exclude)*test*",
    ":(exclude)*.md",
)


def load(platform: pathlib.Path = PLATFORM) -> dict[str, Any]:
    return json.loads((platform / REGISTRY / "registry.json").read_text(encoding="utf-8"))


def short(subject: str) -> str:
    return subject.removeprefix("foundation-platform.")


def schema_file(subject: str, revision: dict[str, Any]) -> pathlib.Path:
    return REGISTRY / short(subject) / str(revision["major"]) / f"{revision['revision']}.schema.json"


def schema_of(platform: pathlib.Path, subject: str, revision: dict[str, Any]) -> dict[str, Any]:
    return json.loads((platform / schema_file(subject, revision)).read_text(encoding="utf-8"))


def canonical(subject: str, major: int) -> str:
    """The string a document of `major` names in `schema_version` (`<subject>.v<major>`)."""
    return f"{subject}.v{major}"


def identities(entry: dict[str, Any]) -> list[str]:
    """Every `schema_version` a document of the subject may carry: the canonical one, the one the
    producer writes, then the strings documents were served under before the registry (`aliases`)."""
    revision = current(entry)
    found = [canonical(entry["subject"], revision["major"])]
    for string in [revision["schema_version"], *(revision.get("aliases") or [])]:
        if string not in found:
            found.append(string)
    return found


def current(entry: dict[str, Any]) -> dict[str, Any]:
    """The subject's one revision: the one its producer writes."""
    return entry["revision"]


def subject_of_lane(registry: dict[str, Any], lane: str) -> dict[str, Any] | None:
    """The subject of the lane's documents (not of a part of them, such as the building pages)."""
    return next((entry for entry in registry["subjects"]
                 if entry["owner"].get("lane") == lane and "part" not in entry["owner"]), None)


def owner_key(entry: dict[str, Any]) -> tuple[str | None, str | None]:
    """What a subject is the schema of: a lane's documents, a part of them, or a serving surface."""
    owner = entry.get("owner") or {}
    return (owner.get("lane") or owner.get("surface"), owner.get("part"))


# --- the schema subset -------------------------------------------------------------------------


def types(node: dict[str, Any]) -> set[str] | None:
    value = node.get("type")
    if value is None:
        return None
    return {value} if isinstance(value, str) else set(value)


def keyword_violations(node: Any, at: str) -> list[str]:
    if not isinstance(node, dict):
        return [f"{at or '<root>'}: a schema is an object"]
    found = [f"{at or '<root>'}: keyword {key!r} is outside the registry's subset"
             for key in sorted(set(node) - ALLOWED_KEYWORDS)]
    if (kinds := types(node)) is not None and not kinds <= TYPES:
        found.append(f"{at or '<root>'}: unknown type {sorted(kinds - TYPES)}")
    for name, inner in (node.get("properties") or {}).items():
        found += keyword_violations(inner, f"{at}.{name}" if at else name)
    missing = set(node.get("required", [])) - set(node.get("properties") or {})
    if missing:
        found.append(f"{at or '<root>'}: requires undeclared {sorted(missing)}")
    if "items" in node:
        found += keyword_violations(node["items"], f"{at}[]")
    return found


def record_of(schema: dict[str, Any]) -> list[dict[str, Any]]:
    """The schema as a field record (`contracts/by-pnu-documents` grammar): every property path, an
    array's items under `<field>[]`, and whether it is required."""
    out: list[dict[str, Any]] = []

    def walk(node: dict[str, Any], at: str) -> None:
        if "items" in node:
            walk(node["items"], f"{at}[]")
        required = set(node.get("required", []))
        for name, inner in (node.get("properties") or {}).items():
            path = f"{at}.{name}" if at else name
            out.append({"path": path, "required": name in required})
            walk(inner, path)

    walk(schema, "")
    return sorted(out, key=lambda entry: entry["path"])


def node_at(schema: dict[str, Any], path: str) -> tuple[dict[str, Any], bool] | None:
    """The schema of `path` (record grammar) and whether it is required where it is declared."""
    node, required = schema, True
    for part in path.split("."):
        items = part.endswith("[]")
        name = part.removesuffix("[]")
        properties = node.get("properties") or {}
        if name not in properties:
            return None
        required = name in node.get("required", [])
        node = properties[name]
        if items:
            if "items" not in node:
                return None
            node = node["items"]
    return node, required


def readable(reader: dict[str, Any], writer: dict[str, Any], at: str = "") -> list[str]:
    """Why a reader of `reader` cannot read every document `writer` admits; empty when it can."""
    where = at or "<root>"
    found = []
    want, have = types(reader), types(writer)
    if want is not None:
        if have is None:
            found.append(f"{where}: the writer admits any type, the reader {sorted(want)}")
        else:
            widened = {t for t in have if t not in want and not (t == "integer" and "number" in want)}
            if widened:
                found.append(f"{where}: the writer admits {sorted(widened)}, the reader only {sorted(want)}")
    if "enum" in reader and not reader.get("x-open-enum"):
        extra = set(writer["enum"]) - set(reader["enum"]) if "enum" in writer else {"<any>"}
        if extra:
            found.append(f"{where}: the writer admits {sorted(map(str, extra))} outside the reader's closed enum")
    if "pattern" in reader and writer.get("pattern") != reader["pattern"]:
        found.append(f"{where}: the writer's pattern {writer.get('pattern')!r} is not the reader's {reader['pattern']!r}")
    written = writer.get("properties") or {}
    writer_required = set(writer.get("required", []))
    for name, inner in (reader.get("properties") or {}).items():
        path = f"{at}.{name}" if at else name
        if name in reader.get("required", []) and name not in writer_required:
            found.append(f"{path}: the reader requires it and the writer may omit it")
        if name in written:
            found += readable(inner, written[name], path)
    if "items" in reader and "items" in writer:
        found += readable(reader["items"], writer["items"], f"{at}[]")
    elif "items" in reader:
        found.append(f"{where}[]: the writer's items admit any value")
    return found


def full(old: dict[str, Any], new: dict[str, Any]) -> list[str]:
    """FULL: the new revision reads the old documents and the old reader reads the new ones."""
    return ([f"new reads old: {why}" for why in readable(new, old)]
            + [f"old reads new: {why}" for why in readable(old, new)])


# --- the registry's rules ----------------------------------------------------------------------


def check_subject(platform: pathlib.Path, entry: dict[str, Any], connections: dict[str, Any]) -> list[str]:
    subject = entry.get("subject", "")
    out = []

    def fail(message: str) -> None:
        out.append(f"{subject}: {message}")

    if not re.fullmatch(r"foundation-platform\.[a-z][a-z0-9_]*", subject):
        return [f"{subject!r}: a subject is foundation-platform.<snake_case name>"]
    if entry.get("format") != "JSON":
        fail("format must be JSON (root ADR-0336 §2; Avro events join later)")
    if entry.get("compatibility") not in COMPATIBILITY_MODES:
        fail(f"compatibility must be one of {COMPATIBILITY_MODES}")
    revision = entry.get("revision")
    if not isinstance(revision, dict):
        return out + [f"{subject}: names no revision"]
    number, major = revision.get("revision"), revision.get("major")
    if not all(isinstance(n, int) and n >= 1 for n in (number, major)):
        return out + [f"{subject}: its revision names a major and a revision number, both from 1"]
    if entry.get("major") != major:
        fail(f"major {entry.get('major')} is not its revision's major {major}")
    label = f"revision {number}"
    if not revision.get("legacy") and revision["schema_version"] != canonical(subject, major):
        fail(f"{label}: schema_version must be {canonical(subject, major)}; the revision goes in schema_revision")
    aliases = revision.get("aliases") or []
    if not isinstance(aliases, list) or any(not isinstance(a, str) or not a.startswith(f"{subject}.v") for a in aliases) \
            or len(set(aliases)) != len(aliases) or set(aliases) & {canonical(subject, major), revision["schema_version"]}:
        fail(f"{label}: aliases are the other {subject}.v<n> strings documents were served under, each once")
    if not DECISION_ID.fullmatch(revision.get("decision") or "") or not (revision.get("reason") or "").strip():
        fail(f"{label}: names no decision (ADR-NNNN) and reason")
    path = platform / schema_file(subject, revision)
    if not path.is_file():
        return out + [f"{subject}: {label}: no schema file {schema_file(subject, revision)}"]
    schema = json.loads(path.read_text(encoding="utf-8"))
    out += [f"{subject} {label}: {why}" for why in keyword_violations(schema, "")]
    if schema.get("$schema") != "https://json-schema.org/draft/2020-12/schema" or types(schema) != {"object"}:
        fail(f"{label}: a document schema is a JSON Schema 2020-12 object")
    version = (schema.get("properties") or {}).get("schema_version", {})
    if "schema_version" not in schema.get("required", []) or sorted(version.get("enum", [])) != sorted(identities(entry)):
        fail(f"{label}: schema_version is required and admits exactly the subject's strings {identities(entry)}")
    if not revision.get("legacy"):
        declared = (schema.get("properties") or {}).get("schema_revision")
        if declared is None or types(declared) != {"integer"} or "schema_revision" in schema.get("required", []):
            fail(f"{label}: declares schema_revision, an optional integer (old documents have none)")
    out += check_consumers(platform, entry)
    owner = entry.get("owner") or {}
    if "surface" in owner:
        # A document that is not by PNU (root ADR-0456): its owner is the connection contract's
        # top-level block that serves it, never also a lane.
        surface = owner["surface"]
        if "lane" in owner or surface in ("by_pnu_lanes", "connections") or not isinstance(connections.get(surface), dict):
            fail(f"owner.surface {surface!r} is no serving block of config/r2-connections.contract.json, or names a lane too")
        return out
    lanes = connections["by_pnu_lanes"]
    lane = owner.get("lane")
    line = lanes.get(lane)
    if "part" in owner and (lane not in HOST_LANES or not re.fullmatch(r"[a-z][a-z0-9_]*", str(owner["part"]))):
        fail(f"owner.part {owner['part']!r}: only a host lane's documents have parts, named in snake_case")
    if lane in HOST_LANES:
        # A host lane's gateway block states no document schema: the publisher compiles the
        # subject's strings in (HOST_SCHEMAS).
        if not isinstance(connections.get(f"{lane}_by_pnu_gateway"), dict):
            fail(f"owner.lane {lane!r} has no {lane}_by_pnu_gateway block in config/r2-connections.contract.json")
    elif line is None:
        fail(f"owner.lane {lane!r} is no by_pnu_lanes line of config/r2-connections.contract.json")
    else:
        stated = sorted(f for f in ("document_schema_version", "document_schema_version_reason", "document_schema_expands") if f in line)
        if stated:
            fail(f"by_pnu_lanes.{lane} states {stated}; a registered subject's versions live in the registry only")
    return out


def check_consumers(platform: pathlib.Path, entry: dict[str, Any]) -> list[str]:
    """The pacts (Pact's consumer-driven contracts): the subject's revision declares every path a
    consumer reads and guarantees each path it requires."""
    subject = entry["subject"]
    out = []
    revision = current(entry)
    schemas = ({revision["revision"]: schema_of(platform, subject, revision)}
               if (platform / schema_file(subject, revision)).is_file() else {})
    newest = schemas.get(revision["revision"])
    names = set()
    for consumer in entry.get("consumers") or []:
        name = consumer.get("name", "")
        if not name or name in names or not (consumer.get("reason") or "").strip() or not consumer.get("at"):
            out.append(f"{subject}: consumer {name!r} needs a unique name, where it reads (at) and a reason")
        names.add(name)
        optional = {read.get("path") for read in consumer.get("reads", []) if read.get("required") is False}
        for read in consumer.get("reads", []):
            path, required = read.get("path", ""), read.get("required")
            if not PATH.match(path) or not isinstance(required, bool):
                out.append(f"{subject}: consumer {name} reads {read!r}, not a path and whether it is required")
                continue
            if newest is not None and node_at(newest, path) is None:
                out.append(f"{subject}: consumer {name} reads {path}, which revision {current(entry)['revision']} does not declare")
            if required:
                for number, schema in schemas.items():
                    if not guaranteed(schema, path, optional):
                        out.append(f"{subject}: consumer {name} requires {path}, which revision {number} does not guarantee")
    return out


def guaranteed(schema: dict[str, Any], path: str, optional: set[str]) -> bool:
    """Whether a document of `schema` holds `path` whenever the consumer looks for it: required where
    it is declared, or under a field this revision lacks that the consumer reads as optional (a
    round's photos, which revision 1 has none of: the photo's hash is required of every photo)."""
    parts = path.split(".")
    for end in range(1, len(parts) + 1):
        prefix = ".".join(parts[:end])
        if node_at(schema, prefix) is None:
            return end < len(parts) and prefix.removesuffix("[]") in optional
    found = node_at(schema, path)
    return found is not None and found[1]


def wire_strings_by_hand(root: pathlib.Path, registry: dict[str, Any]) -> list[str]:
    """Source files outside the registry that spell a registered subject's versioned string: a
    hand-written allow-list a consumer keeps beside the registry (2026-10-29: the web's z.enum and
    the monitor's manifest record each refused the public auction's v2)."""
    out = []
    for entry in registry["subjects"]:
        needle = f"{entry['subject']}.v"
        result = subprocess.run(["git", "-C", str(root), "grep", "-l", "-F", needle, "--", ".", *WIRE_STRING_ALLOWED],
                                capture_output=True, text=True, check=False)
        if result.returncode not in (0, 1):
            out.append(f"cannot search the tree for {needle}: {redact(result.stderr).strip()}")
        out += [f"{path}: spells {needle}<n> by hand; read the subject's major from the registry (root ADR-0336)"
                for path in result.stdout.split()]
    return out


def evolved_since(platform: pathlib.Path, base: str) -> list[str]:
    """Standard schema evolution against `base`: a subject stays, and a changed schema is the next
    revision of its major, FULL compatible with the one it replaces and reading every string that one
    read (a rename or a removal is a new major), or a new major; a new revision is never legacy."""
    root = pathlib.Path(subprocess.run(["git", "-C", str(platform), "rev-parse", "--show-toplevel"],
                                       capture_output=True, text=True, check=True).stdout.strip())
    prefix = platform.resolve().relative_to(root.resolve()).as_posix()
    merge_base = subprocess.run(["git", "-C", str(root), "merge-base", base, "HEAD"], capture_output=True, text=True, check=False)
    if merge_base.returncode != 0:
        return [f"cannot find the merge base of {base} and HEAD"]
    at = merge_base.stdout.strip()

    def show(path: pathlib.Path) -> str | None:
        shown = subprocess.run(["git", "-C", str(root), "show", f"{at}:{prefix}/{path.as_posix()}"],
                               capture_output=True, text=True, check=False, encoding="utf-8")
        return shown.stdout if shown.returncode == 0 else None

    # registry.json is generated from the declared definitions (root ADR-0418): read it at the merge
    # base as that commit generated it, or as it was committed before the definitions existed.
    generator = pathlib.Path(__file__).resolve().parents[3] / "scripts" / "catalog" / "declared_definitions.py"
    shown = subprocess.run([sys.executable, str(generator), "show",
                            "--root", str(root), "--rev", at, "--path", f"{prefix}/{REGISTRY.as_posix()}/registry.json"],
                           capture_output=True, text=True, check=False, encoding="utf-8")
    before_text = shown.stdout if shown.returncode == 0 else None
    if before_text is None:
        return []
    before = {entry["subject"]: entry for entry in json.loads(before_text)["subjects"]}
    now = {entry["subject"]: entry for entry in load(platform)["subjects"]}
    out = []
    for subject, entry in before.items():
        if subject not in now:
            out.append(f"{subject}: removed from the registry; a subject is retired, never deleted")
            continue
        old, new = current(entry), current(now[subject])
        old_path, new_path = schema_file(subject, old), schema_file(subject, new)
        old_text = show(old_path)
        new_text = (platform / new_path).read_text(encoding="utf-8") if (platform / new_path).is_file() else None
        if old == new and old_text == new_text:
            continue
        if new["major"] < old["major"] or (new["major"] == old["major"] and new["revision"] != old["revision"] + 1):
            out.append(f"{subject}: revision {old['major']}.{old['revision']} is replaced by {new['major']}.{new['revision']}; "
                       "a change is the next revision of its major or a new major")
            continue
        if new.get("legacy"):
            out.append(f"{subject}: revision {new['revision']} is added as legacy; only strings served before the registry are")
        if new["major"] > old["major"]:
            if (string := canonical(subject, new["major"])) in identities(entry):
                out.append(f"{subject}: major {new['major']}'s string {string} is one stored documents of major "
                           f"{old['major']} carry; take a major above every string they carry")
            continue
        if old_text is None or new_text is None:
            continue
        if missing := sorted(set(identities(entry)) - set(identities(now[subject]))):
            out.append(f"{subject}: revision {new['revision']} no longer reads {missing}, which stored documents carry")
        for why in full(json.loads(old_text), json.loads(new_text)):
            out.append(f"{subject}: revision {new['revision']} is not FULL compatible with revision {old['revision']} "
                       f"(a rename or a removal is a new major): {why}")
    return out


def check(platform: pathlib.Path = PLATFORM, base: str | None = None) -> list[str]:
    registry = load(platform)
    out = []
    if registry.get("schema_version") != 1 or not isinstance(registry.get("subjects"), list):
        return ["registry.json: schema_version 1 with a list of subjects"]
    connections = json.loads((platform / "config/r2-connections.contract.json").read_text(encoding="utf-8"))
    subjects = [entry.get("subject") for entry in registry["subjects"]]
    if len(set(subjects)) != len(subjects):
        out.append("registry.json: a subject is listed twice")
    owners = [owner_key(entry) for entry in registry["subjects"]]
    if len(set(owners)) != len(owners):
        out.append("registry.json: two subjects name the same owner lane (and part) or surface")
    for entry in registry["subjects"]:
        out += check_subject(platform, entry, connections)
    # A pack lane's document schema is its subject here and nowhere else (root ADR-0336): the lane
    # derives no version for a lane the registry does not list.
    owned = {(entry.get("owner") or {}).get("lane") for entry in registry["subjects"]}
    for lane, line in connections["by_pnu_lanes"].items():
        if isinstance(line, dict) and lane not in owned:
            out.append(f"by_pnu_lanes.{lane} is a pack lane whose subject the registry does not list; declare it in the lane's definition (published_schemas)")
    listed = {schema_file(e["subject"], current(e)).as_posix() for e in registry["subjects"]
              if isinstance(e.get("revision"), dict) and isinstance(current(e).get("major"), int)
              and isinstance(current(e).get("revision"), int)}
    for path in sorted((platform / REGISTRY).rglob("*.schema.json")):
        if path.relative_to(platform).as_posix() not in listed:
            out.append(f"{path.relative_to(platform).as_posix()}: a schema file no revision names")
    out += wire_strings_by_hand(platform.parents[1], registry)
    written = platform / HOST_SCHEMAS
    if not written.is_file() or written.read_text(encoding="utf-8") != host_schemas(registry):
        out.append(f"{HOST_SCHEMAS.as_posix()} is not what the registry generates; run `python3 scripts/schema_registry.py generate`")
    if base:
        out += evolved_since(platform, base)
    return out


def host_schemas(registry: dict[str, Any]) -> str:
    """The Rust constants of each host lane subject: the string the publisher writes, the other
    strings of its major (a served document of one of them is read and patched over, root
    ADR-0320), and the revision its documents carry once the registry made one."""
    lines = [
        "//! Generated by `scripts/schema_registry.py generate` from contracts/schema-registry (root",
        "//! ADR-0336): the document schemas of the host lanes, whose documents the publisher's Rust types",
        "//! write. Do not edit; change the subject's revision in its definition (published_schemas) and",
        "//! regenerate. `scripts/schema_registry.py check` holds this file to the registry.",
    ]
    for entry in sorted(registry["subjects"], key=lambda e: (owner_key(e)[0] or "", owner_key(e)[1] or "")):
        lane, part = owner_key(entry)
        if lane not in HOST_LANES or "lane" not in entry["owner"]:
            continue
        name = f"{lane}_{part or 'document'}".upper()
        now = current(entry)
        expands = [s for s in identities(entry) if s != now["schema_version"]]
        revision = "None" if now.get("legacy") else f"Some({now['revision']})"
        lines += [
            "",
            f"/// `{entry['subject']}` major {entry['major']}, revision {now['revision']}: what its documents carry in",
            "/// `schema_version`.",
            f"pub const {name}_SCHEMA_VERSION: &str = {json.dumps(now['schema_version'])};",
            "",
            "/// The other strings of the major: documents the export reads and patches over (root ADR-0320).",
            f"pub const {name}_SCHEMA_EXPANDS: &[&str] = &[{', '.join(json.dumps(s) for s in expands)}];",
            "",
            "/// The `schema_revision` its documents carry: none while the current revision is legacy.",
            f"pub const {name}_SCHEMA_REVISION: Option<u32> = {revision};",
        ]
    lines += [
        "",
        "/// Every by-PNU lane's document schema as its subject's current revision writes it, by lane: what a",
        "/// takeover verdict holds each document it renders to (root ADR-0564, Revision 2026-11-22, second).",
        "pub const LANE_DOCUMENT_SCHEMAS: &[(&str, &str)] = &[",
    ]
    for entry in sorted(registry["subjects"], key=lambda e: e["owner"].get("lane") or ""):
        lane, part = owner_key(entry)
        if "lane" not in entry["owner"] or part is not None:
            continue
        path = (pathlib.Path("../../../..") / schema_file(entry["subject"], current(entry))).as_posix()
        lines += [f"    ({json.dumps(lane)}, include_str!({json.dumps(path)})),"]
    lines += ["];"]
    return "\n".join(lines) + "\n"


def can_i_deploy(registry: dict[str, Any], subject: str, major: int, deployed: dict[str, Any]) -> list[str]:
    """Pact's can-i-deploy over the consumers that say what they read (`deployed`: consumer name to
    its capabilities answer): why a document of `subject` major `major` cannot be served to one of
    them; empty when every one reads it. A consumer whose answer names no majors of the subject
    reads none of them."""
    if all(entry["subject"] != subject for entry in registry["subjects"]):
        return [f"{subject} is not a registered subject"]
    out = []
    for name, answer in deployed.items():
        majors = ((answer or {}).get("document_schemas") or {}).get(subject) or []
        if major not in majors:
            out.append(f"{name} reads {subject} majors {majors}, not {major}")
    return out


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("command", choices=("check", "generate"))
    parser.add_argument("--platform", type=pathlib.Path, default=PLATFORM)
    parser.add_argument("--base", help="the pull request base: a changed schema must evolve from it")
    args = parser.parse_args(argv)
    if args.command == "generate":
        (args.platform / HOST_SCHEMAS).write_text(host_schemas(load(args.platform)), encoding="utf-8", newline="\n")
        print(f"wrote {HOST_SCHEMAS.as_posix()}")
        return 0
    failures = check(args.platform, args.base)
    for failure in failures:
        print(f"FAIL schema-registry: {failure}", file=sys.stderr)
    if failures:
        return 1
    print("OK schema-registry")
    return 0


if __name__ == "__main__":
    sys.exit(main())
