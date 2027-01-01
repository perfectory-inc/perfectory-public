"""Each AWS lane's code version, from the Rust it runs (owner 10-31: all data follows code changes).

    python3 code_versions.py --write <path>     every lane's version and parts as JSON (the release image bakes it)
    python3 code_versions.py --explain <lane>   one lane's parts: the files and declared versions its version digests
                                                (<lane>/<section>: one section's, of a lane that makes a document's;
                                                <lane>/<table>: one table's, of the lane of the HUB families)

Dagster's code_version is the version of the logic that makes an asset, not a hash of every source byte
(https://docs.dagster.io/guides/build/assets/asset-versioning-and-caching). Every lane command is a subcommand of one
binary whose crate graph is the whole workspace, so a digest of that graph changed on 251 of ~580 PRs from 12-01 to
12-15 and would have re-run nearly every lane each time. A lane's version is therefore the digest of

- its ENTRY: the Rust modules its command resolves to, with their child modules and the files they include_str!. A
  lane that names a build in its BUILD setting (run-gold-versions) resolves to the build's stage in the build
  registry (kind_versions_build/kinds.rs: the KindBuild whose job is the build, its stage's module); a build the
  registry gives a dataset folder has that folder's dataset.yaml and SQL files for its entry, with the ranges its
  tables' folders give the columns it reads, and no Rust, as has a lane that loads folders from Bronze
  (dataset_object_load.rs) and one that makes the sections of a document (contract `sections`), each of them with a
  version of its own (specs); another command resolves to the modules its dispatch arm in main.rs calls, and reaches
  the arm of every other command it names (a step it starts as its child). A lane that refreshes a table from a
  source's releases (run-silver-refresh) has the export its source contract names;
- its SOURCE, of such a lane: what its source contract says of the rows, in one form wherever it is written (_refreshes):
  the sources, the file within, the place of each column and its type, the key. Written another way, or in another
  file, it is the same version. Each table of the HUB families' one lane has its own (specs);
- the declared CODE_VERSION of every module its entry reaches (`pub const CODE_VERSION: &str = "<n>";`): a shared
  module that can change rows (the legal-dong code change views, place-id rules, shared SQL) declares one and its
  author raises it, as a Gold's author declares its version; the SQL and data files such a module
  include_str!s count by their bytes, so an edit of the legal-dong rule's SQL re-runs every lane that reads it
  (owner 10-31) without a raise;
- its data files: the release files the lane is given (platform_files), a contract counted without its row-neutral
  fields (job_code_version._lane_digest), digested where the lane runs (collect_lane.code_version). A contract an entry
  include_str!s counts the same way, so rewording a reason or a $comment re-runs no lane.

Shared Rust that declares nothing is plumbing (commits, memory, retries) and moves no version. A plumbing change that
changes output anyway is caught in CI by the lanes' fixture outputs: the digest of each lane's expected-row fixtures
(the files under its entry modules' fixtures/ directories, not the test code) and its version are taken at the change's
base (tree_at, from git) and at its head, and a lane whose expected rows moved under an unchanged version fails, naming
the declarations to raise (fixture_verdicts). Nothing is recorded in the tree. Comments and doc comments are not code: editing one moves no version.
Nor is where a name of ours lies (place_free): a crate renamed, split or merged re-runs no lane.
"""

from __future__ import annotations

import functools
import hashlib
import io
import json
import pathlib
import re
import subprocess
import sys
import tarfile
import tomllib

HERE = pathlib.Path(__file__).resolve().parent
from foundation_dagster import job_code_version  # noqa: E402
from foundation_dagster import schedule  # noqa: E402

PLATFORM_ROOT = HERE.parents[1]
CONTRACT = "config/aws-platform.contract.json"
MAIN = "services/foundation-outbox-publisher/src/main.rs"
ENTRY_CRATE = "services/foundation-outbox-publisher"
KIND_REGISTRY = "services/foundation-outbox-publisher/src/kind_versions_build/kinds.rs"
# The registry's parent module, whose use lines name its stages (kinds.rs has `use super::*`).
KIND_REGISTRY_PARENT = ("kind_versions_build",)
# Where the registry's dataset folders lie, and the module that builds one, by how its dataset.yaml cuts the table: a
# folder lane's version counts it by its declaration, so a plumbing change there builds no lane again.
DATASETS = "datasets"
DATASET_ENGINES = {split: ("crates/publisher/foundation-publisher-silver", (module,))
                   for split, module in (("whole", "dataset_whole"), ("object", "dataset_object"))}
# The module that makes the sections of a document from their folders (contract `sections`), counted the same way.
SECTION_ENGINE = ("crates/publisher/foundation-publisher-silver", ("dataset_stage", "section"))
# The lanes that load dataset folders from Bronze: each its command and its folders.
OBJECT_LANES = "services/foundation-outbox-publisher/src/dataset_object_load.rs"
SPLIT = re.compile(r"^split: (\w+)$", re.M)
# A file a dataset.yaml names by its path under the platform: the last word of its line, as build.rs finds it.
NAMED_FILE = re.compile(r"^(?! *#).*?(\S+/\S+\.(?:sql|json))$", re.M)
# The list of every folder: what names it (the build registry, and all that reaches it) runs none of them by that.
DATASET_LIST = ("crates/publisher/foundation-publisher-silver", ("dataset_folders",))
# Where the release image bakes every lane's version (the image carries no Rust sources to compute it from).
BAKED = HERE / "code-versions.json"
SELECTOR = "BUILD"
# The command that keeps a table current from its source's releases, the setting that names its source contract, and the
# files whose every entry is such a contract, with the lane that runs them all (silver_refresh.rs FAMILY_INSTANCE). What
# of a source contract is no row is said under REFRESH_SOURCE (job_code_version.REBUILD_CONTRACT).
REFRESH, REFRESHED = "run-silver-refresh", "LANE"
SOURCE_CONTRACTS = "datasets/silver/*/*-source-objects.json"
FAMILY, FAMILY_FILES = "hub-lane-family", "contracts/lakehouse/hub-lane-family-*.json"
REFRESH_SOURCE = "silver-refresh-source"
TABLES = "contracts/lakehouse/industrial_complex_lakehouse_contracts.json"
# The export of the HUB's files, and the modules that only name its lanes: a lane of theirs is its contract and the export.
HUB_EXPORT = ("crates/publisher/foundation-publisher-silver", ("hub_register_silver_export",))
HUB_LISTS = {("crates/publisher/foundation-publisher-silver", (module,))
             for module in ("hub_register_lanes", "hub_family_silver_export")}
# The export of the land files: its lanes say the header of a file and the column each field of it is.
LAND_EXPORT = "crates/publisher/foundation-publisher-silver/src/land_use_silver_export.rs"
DECLARED = re.compile(r'\bpub(?:\([^)]*\))?\s+const\s+CODE_VERSION\s*:\s*&(?:\'static\s+)?str\s*=\s*"([^"]+)"\s*;')
MOD_DECL = re.compile(r'^(\s*(?:#\[[^\]]*\]\s*)*)(?:pub(?:\([^)]*\))?\s+)?mod\s+([a-z_][a-z0-9_]*)\s*;', re.M)
PATH = re.compile(r'\b(?:crate|super|self|[a-z_][a-z0-9_]*)(?:::[A-Za-z_][A-Za-z0-9_]*)+')
INCLUDED = re.compile(r'\binclude_(?:str|bytes)!\s*\(\s*"([^"]+)"\s*\)')
COMMAND_NAME = re.compile(r'"([a-z0-9]+(?:-[a-z0-9]+)+)"')
TEST_FILE = re.compile(r'(^|/)(tests?\.rs|[^/]*_tests\.rs)$|/tests/')
# Where a module keeps the rows its tests expect (fixtures_beside).
FIXTURES = "fixtures"


# A Rust token that may hold "//" or "/*" without starting a comment (a raw, byte or plain string, a character), or a
# comment (line, doc or block; a nested block comment ends at its first "*/", which leaves text, never drops code).
TOKEN = re.compile(r'(?P<raw>\bb?r(?P<hashes>#*)".*?"(?P=hashes))|(?P<string>b?"(?:\\.|[^"\\])*")'
                   r"|(?P<char>b?'(?:\\.|[^\\'\n])')|(?P<comment>//[^\n]*|/\*.*?\*/)", re.S)


# An include's path: the included file counts by its content (rust_version), so where it lies is no row of a lane.
INCLUDE_PATH = re.compile(r'\b(include_(?:str|bytes)!)\s*\(\s*(?:b?r#*)?"[^"]*"#*\s*\)')


def code_text(text: str) -> str:
    """Rust source without its comments (line, block and doc) and its include paths, its other strings and characters
    kept as written, and without blank lines or trailing spaces."""
    kept = TOKEN.sub(lambda match: "" if match.group("comment") else match.group(0), INCLUDE_PATH.sub(r"\1()", text))
    return "\n".join(line.rstrip() for line in kept.splitlines() if line.strip())


USE = re.compile(r'\buse\s[^;]*;', re.S)
# Who may name an item says nothing of what it does: one that another crate comes to use is made `pub`.
VISIBILITY = re.compile(r'\bpub(?:\s*\([^)]*\))?\s+')
# The modules before a name (`foundation_base::catalog::` of `foundation_base::catalog::Settings::read`).
MODULES_OF_A_PATH = re.compile(r'(?<![\w:])([a-z_][a-z0-9_]*)\s*::\s*(?:[a-z_][a-z0-9_]*\s*::\s*)*(?=[A-Za-z_])')
# rustfmt's comma after the last argument of a call it wraps.
LAST_COMMA = re.compile(r',(?=[)\]}])')


def place_free(code: str, ours: frozenset[str] = frozenset()) -> str:
    """What a version digests of `code` (a code_text): what it does, not where what it names lies. Left out are the
    whitespace between its tokens, who may name an item (`pub`), the modules before a name of our own (`ours`: the
    workspace's crates and modules) and the use lines that bring one in, so rustfmt laying a line out again, a crate
    renamed, split or merged and a module moved move no version. A name given to an item (`f as g`) and every name of
    another's crate count. What this does not see: a use line that brings in another function of the same name; the
    lanes' expected rows do (fixture_verdicts)."""
    ours = ours | {"crate", "super", "self"}

    def unplaced(text: str) -> str:
        return MODULES_OF_A_PATH.sub(lambda path: "" if path[1] in ours else path[0], text)

    def used(line: re.Match) -> str:
        brought = line[0][3:-1]
        if re.match(r'\s*(?:::)?\s*(\w+)', brought)[1] not in ours:
            return line[0]
        return " ".join(f"use {name};" for name in re.findall(r'\w+\s+as\s+\w+', brought))

    def plain(text: str) -> str:
        return LAST_COMMA.sub("", re.sub(r"\s+", "", VISIBILITY.sub("", unplaced(USE.sub(used, text)))))

    out, at = [], 0
    for match in TOKEN.finditer(code):
        out += [plain(code[at:match.start()]), match.group(0)]
        at = match.end()
    return "".join([*out, plain(code[at:])])


@functools.cache
def _read(platform: pathlib.Path, relative: str) -> str:
    try:
        return (platform / relative).read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        return ""


@functools.cache
def _code(platform: pathlib.Path, relative: str) -> str:
    return code_text(_read(platform, relative))


@functools.cache
def _crate_names(platform: pathlib.Path) -> dict[str, str]:
    """{the name a crate is used by in Rust paths: its crate directory}."""
    binaries, _ = job_code_version._crates(platform)
    names = {}
    for directory in set(binaries.values()):
        manifest = tomllib.loads(_read(platform, f"{directory}/Cargo.toml"))
        names[manifest.get("lib", {}).get("name") or manifest["package"]["name"].replace("-", "_")] = directory
    return names


@functools.cache
def _our_names(platform: pathlib.Path) -> frozenset[str]:
    """The names of the workspace's crates and of their modules."""
    crates = _crate_names(platform)
    modules = {name for directory in set(crates.values()) for source in (platform / directory / "src").rglob("*.rs")
               for _, name in MOD_DECL.findall(_code(platform, source.relative_to(platform).as_posix()))}
    return frozenset(crates) | modules


def _root(platform: pathlib.Path, crate: str) -> str | None:
    return next((f"{crate}/src/{name}" for name in ("lib.rs", "main.rs") if (platform / crate / "src" / name).is_file()),
                None)


@functools.cache
def _module_file(platform: pathlib.Path, crate: str, path: tuple) -> str | None:
    """The file of module `path` of `crate`, through each parent's own declaration (a #[path] included)."""
    if not path:
        return _root(platform, crate)
    return _children(platform, crate, path[:-1]).get(path[-1])


@functools.cache
def _children(platform: pathlib.Path, crate: str, path: tuple) -> dict[str, str]:
    """{child module: its file} that module `path` of `crate` declares, test modules left out."""
    own = _module_file(platform, crate, path)
    if own is None:
        return {}
    here = pathlib.PurePosixPath(own)
    beside = here.parent if here.name in ("lib.rs", "main.rs", "mod.rs") else here.parent / here.stem
    found = {}
    for match in MOD_DECL.finditer(_code(platform, own)):
        attributes, name = match.groups()
        if "cfg(test)" in attributes:
            continue
        explicit = re.search(r'path\s*=\s*"([^"]+)"', attributes)
        candidates = [str(here.parent / explicit.group(1))] if explicit else [f"{beside}/{name}.rs", f"{beside}/{name}/mod.rs"]
        for candidate in candidates:
            if (platform / candidate).is_file() and not TEST_FILE.search(candidate):
                found[name] = candidate
                break
    return found


def _longest_module(platform: pathlib.Path, crate: str, path: tuple) -> tuple:
    while path and _module_file(platform, crate, path) is None:
        path = path[:-1]
    return path


def _with_children(platform: pathlib.Path, crate: str, path: tuple) -> set[str]:
    """The files of module `path` and of every module under it."""
    files, todo = set(), [path]
    while todo:
        each = todo.pop()
        if (own := _module_file(platform, crate, each)) is not None:
            files.add(own)
            todo.extend(each + (child,) for child in _children(platform, crate, each))
    return files


@functools.cache
def _expand(text: str) -> str:
    """use a::{b, c::d} as a::b a::c::d, innermost first."""
    group = re.compile(r'((?:[A-Za-z_][A-Za-z0-9_]*::)+)\{([^{}]*)\}')
    for _ in range(8):
        expanded = group.sub(lambda m: " ".join(m.group(1) + part.strip() for part in m.group(2).split(",")
                                                if part.strip() and part.strip() != "self"), text)
        if expanded == text:
            break
        text = expanded
    return text


@functools.cache
def _aliases(platform: pathlib.Path, crate: str, path: tuple) -> dict[str, list[str]]:
    """{a name module `path`'s use lines bring in: the path it stands for} (`use a::b;`, `use a::{b as c};`)."""
    own = _module_file(platform, crate, path)
    found = {}
    for line in re.findall(r'\buse\s+([^;]*);', _expand(_code(platform, own) if own else ""), flags=re.S):
        for each in line.split():
            each = each.strip(",")
            named = re.fullmatch(r'((?:[A-Za-z_][A-Za-z0-9_]*::)+[A-Za-z_][A-Za-z0-9_]*)(?:\s+as\s+[A-Za-z_]+)?', each)
            if named:
                segments = named.group(1).split("::")
                found.setdefault(segments[-1], segments)
        for original, alias in re.findall(r'((?:[A-Za-z_][A-Za-z0-9_]*::)+[A-Za-z_][A-Za-z0-9_]*)\s+as\s+([A-Za-z_][A-Za-z0-9_]*)', line):
            found[alias] = original.split("::")
    return found


def _targets(platform: pathlib.Path, crate: str, path: tuple, text: str) -> set[tuple]:
    """The (crate, module) pairs the code `text` of module `path` names."""
    names, kids, root_kids = _crate_names(platform), _children(platform, crate, path), _children(platform, crate, ())
    aliases = _aliases(platform, crate, path)
    found = set()
    for match in PATH.finditer(_expand(text)):
        head, *rest = match.group(0).split("::")
        if head in aliases and head not in kids and aliases[head][0] != head:
            head, *more = aliases[head]
            rest = more + rest
        if head == "crate":
            target = (crate, tuple(rest))
        elif head == "super":
            target = (crate, path[:-1] + tuple(rest))
        elif head == "self":
            target = (crate, path + tuple(rest))
        elif head in kids:
            target = (crate, path + (head, *rest))
        elif head in names and names[head] != crate:
            target = (names[head], tuple(rest))
        elif head in root_kids:
            target = (crate, (head, *rest))
        else:
            continue
        found.add((target[0], _longest_module(platform, *target)))
    return found


@functools.cache
def _module_targets(platform: pathlib.Path, crate: str, path: tuple) -> frozenset:
    own = _module_file(platform, crate, path)
    text = _code(platform, own) if own else ""
    if not path:
        text = "\n".join(re.findall(r'\buse\s[^;]*;', text, flags=re.S))
    found = _targets(platform, crate, path, text)
    if crate == ENTRY_CRATE and path:
        # A lane that starts another command of the binary as its child names it by its name (lineage_stewardship_lane).
        variants = _dispatch(platform)[0]
        for command in set(COMMAND_NAME.findall(text)) & set(variants):
            found |= arm_modules(platform, command)
    return frozenset(found)


def reach(platform: pathlib.Path, entry_modules: set[tuple], lists: frozenset = frozenset()) -> set[str]:
    """Every module file `entry_modules` reach by the paths their code names (over-approximate: an item named in a
    module counts the whole module; a crate root counts only what its use lines name; the build registry counts none of the stages it lists, for a
    lane that builds one resolves to that stage itself; nor does what names the modules of `lists` but is none of them)."""
    files, seen, todo = set(), set(lists - entry_modules), list(entry_modules)
    while todo:
        crate, path = todo.pop()
        if (crate, path) in seen or (crate, path) == DATASET_LIST or (
                (crate, path[:1]) == (ENTRY_CRATE, KIND_REGISTRY_PARENT)):
            continue
        seen.add((crate, path))
        own = _module_file(platform, crate, path)
        if own is None or TEST_FILE.search(own):
            continue
        files.add(own)
        if path:
            todo.extend((crate, path + (child,)) for child in _children(platform, crate, path))
        todo.extend(_module_targets(platform, crate, path) - seen)
    return files


@functools.cache
def _dispatch(platform: pathlib.Path) -> tuple[dict, dict]:
    """({command name: its Command variant}, {variant: the code of its dispatch arm})."""
    text = _code(platform, MAIN)
    variants = dict(re.findall(r'#\[command\(name\s*=\s*"([^"]+)"[^\]]*\]\s*(?:#\[[^\]]*\]\s*)*([A-Z][A-Za-z0-9]*)', text))
    body = text[text.index("let future"):]
    arms = {}
    starts = list(re.finditer(r'(?:^|\n)\s*(?:#\[cfg[^\n]*\n\s*)?Command::([A-Z][A-Za-z0-9]*)\b[^\n]*?=>', body))
    for index, match in enumerate(starts):
        end = starts[index + 1].start() if index + 1 < len(starts) else len(body)
        arms[match.group(1)] = arms.get(match.group(1), "") + body[match.end():end]
    return variants, arms


def _kebab(variant: str) -> str:
    return re.sub(r'(?<!^)([A-Z])', r'-\1', variant).lower()


def arm_modules(platform: pathlib.Path, command: str) -> set[tuple]:
    """The (crate, module) pairs `command`'s dispatch arm calls; KeyError for a command main.rs does not dispatch."""
    variants, arms = _dispatch(platform)
    variant = variants.get(command) or next((name for name in arms if _kebab(name) == command), None)
    if variant is None or variant not in arms:
        raise KeyError(f"{command} is no command {MAIN} dispatches")
    return {target for target in _targets(platform, ENTRY_CRATE, (), arms[variant]) if target[1]}


DEFINITION = re.compile(r'\b(?:const|static)\s+([A-Za-z_][A-Za-z0-9_]*)\s*:')


@functools.cache
def _kind_stages(platform: pathlib.Path) -> dict[str, str]:
    """{build command: the name of its stage} from the build registry's KindBuild literals."""
    text = _code(platform, KIND_REGISTRY)
    return dict(re.findall(r'\bjob:\s*"([^"]+)"[^}&]*&\s*([A-Za-z_][A-Za-z0-9_:]*)', text))


@functools.cache
def _definitions(platform: pathlib.Path) -> dict[str, tuple]:
    """{const or static name: the first (crate, module) that defines it}, walked once for every stage asked."""
    found = {}
    for crate in sorted(set(_crate_names(platform).values())):
        todo = [()]
        while todo:
            path = todo.pop()
            own = _module_file(platform, crate, path)
            if own is None:
                continue
            if path:
                for name in DEFINITION.findall(_code(platform, own)):
                    found.setdefault(name, (crate, path))
            todo.extend(path + (child,) for child in _children(platform, crate, path))
    return found


def _defining_module(platform: pathlib.Path, name: str) -> tuple | None:
    """The (crate, module) whose file defines the const or static `name`: the one the registry's use lines import it
    from, since a bare name may be defined twice (a stage's and another module's table name); else the first module that defines its last path segment."""
    head, *rest = name.split("::")
    imported = _aliases(platform, ENTRY_CRATE, KIND_REGISTRY_PARENT).get(head)
    found = _targets(platform, ENTRY_CRATE, KIND_REGISTRY_PARENT, "::".join(imported + rest)) if imported else set()
    return next(iter(found)) if len(found) == 1 else _definitions(platform).get(name.split("::")[-1])


@functools.cache
def _kind_folders(platform: pathlib.Path) -> dict[str, str]:
    """{build command: the path under datasets/ of the folder it is built from} from the same registry."""
    return dict(re.findall(r'\bjob:\s*"([^"]+)"[^}]*?\bPartitioning::Folder\(\s*"([^"]+)"\s*\)',
                           _code(platform, KIND_REGISTRY), flags=re.S))


@functools.cache
def _object_folders(platform: pathlib.Path) -> dict[str, list[str]]:
    """{lane command: the paths under datasets/ of the folders it loads from Bronze} from OBJECT_LANES."""
    return {command: re.findall(r'"([^"]+)"', folders) for command, folders in
            re.findall(r'\bcommand:\s*"([^"]+)"[^}]*?\bfolders:\s*&\[([^\]]*)\]', _code(platform, OBJECT_LANES), flags=re.S)}


def _folders(platform: pathlib.Path, lane: dict) -> list[str]:
    """The paths under datasets/ of the folders `lane` builds its rows from; none for a lane built by a stage. Of a lane
    that makes the sections of a document, every section's, or that of the one its entry names (specs)."""
    if within := lane.get("sections"):
        return [f"{within}/{name}" for name in ([lane["section"]] if "section" in lane else sorted(
            path.parent.name for path in (platform / DATASETS / within).glob("*/dataset.yaml")))]
    built = _kind_folders(platform).get(lane.get("environment", {}).get(SELECTOR))
    return [built] if built else _object_folders(platform).get(lane.get("command"), [])


@functools.cache
def _ranges(platform: pathlib.Path) -> dict[str, dict[str, str]]:
    """{table: {each column its folder gives a range: the range, by its place there (job_code_version.split)}}."""
    found = {}
    for path in sorted((platform / DATASETS).glob("*/*/dataset.yaml")):
        relative = path.relative_to(platform).as_posix()
        folder = job_code_version._said(relative, _read(platform, relative))
        for column, said in folder.get("columns", {}).items():
            if "range" in said:
                found.setdefault(folder["table"], {})[column] = f"{relative}#/columns/{column}/range"
    return found


def _folder_files(platform: pathlib.Path, lane: dict) -> set[str]:
    """The definition and SQL files of `lane`'s dataset folders, the files they name, and the ranges of the columns they
    are given: who reads one as written counts none."""
    files = set()
    for folder in _folders(platform, lane):
        directory = f"{DATASETS}/{folder}"
        text = _read(platform, f"{directory}/dataset.yaml")
        files |= {f"{directory}/dataset.yaml", *NAMED_FILE.findall(text),
                  *(path.relative_to(platform).as_posix() for path in (platform / directory).glob("*.sql"))}
        definition = job_code_version._said("dataset.yaml", text)
        for part in (definition, *definition.get("steps", {}).values()):
            for read in part.get("reads", {}).values():
                ranges = _ranges(platform).get(read.get("table"), {})
                files |= {ranges[column] for column in read.get("columns", ()) if column in ranges}
    return files


def _families(platform: pathlib.Path) -> dict[str, dict]:
    """{table: its source contract} of every lane of the HUB families' files, as hub_lane_family.rs derives one."""
    found = {}
    for path in sorted(platform.glob(FAMILY_FILES)):
        for name, said in json.loads(path.read_text(encoding="utf-8"))["lanes"].items():
            snake = name.replace("-", "_")
            table = said.get("table", f"silver.{snake}")
            found[table] = {
                "schema_version": 1, "inner_file": said["inner_file"], "csv_delimiter": "|", "encoding": "utf-8",
                "has_header": False, "column_count": said["column_count"],
                "columns": {column: {"index": index} for column, (index, _) in said["columns"].items()},
                "silver_refresh": {"table": table, "roles": {"source": f"hubgokr__{snake}"},
                                   "export": f"export-{name}-silver-handoff",
                                   "compare": {"bucket_prefix_length": said["bucket_prefix_length"]}},
                **({"row_key": said["key"]} if said["key"] != "column" else {}),
                **({"joins_broken_lines": True} if "broken_lines" in said else {})}
    return found


@functools.cache
def _land_files(platform: pathlib.Path) -> dict[str, dict]:
    """{export command: how it reads the land files}: the `header`, each field of it with the column that reads it or None,
    and `changes`, how the daily files are laid on the full ones, of a source that has them."""
    crate, name = LAND_EXPORT.split("/src/")
    text = _code(platform, LAND_EXPORT)
    found = {}
    for command, lane in re.findall(r'"(export-[a-z-]+)"\s*=>\s*&([A-Z_]+)', text):
        defining = _definitions(platform).get(lane)
        at = _code(platform, _module_file(platform, *defining)) if defining else text
        said = re.search(rf'\bconst {lane}: Lane = Lane \{{.*?expected_header: &\[(.*?)\],.*?csv_columns: &\[(.*?)\],\n', at, re.S)
        fields = re.findall(r'"([^"]*)"', said[1])
        columns = [column or None for column in re.findall(r'\bNone\b|Some\(\s*"([^"]+)"', said[2])]
        found[command] = {"header": dict(zip(fields, columns, strict=True))}
        if changes := re.search(rf'\bconst {lane}: Lane = Lane \{{(?:(?!\n\}};).)*?\bchanges: Some\([\w:]+ \{{(.*?)\n    \}}\),', at, re.S):
            said = dict(re.findall(r"^ +(\w+): (.*?),$", changes[1], re.M | re.S))
            texts = {name: re.findall(r'"((?:[^"\\]|\\.)*)"', value) for name, value in said.items()}
            found[command]["changes"] = {"member_prefix": texts["member_prefix"][0], "renamed": dict([texts["renamed"]] if texts["renamed"] else []),
                                         "ended_when": texts["ended_when"][0], "named_by": texts["named_by"]}
    return found


@functools.cache
def _refreshes(platform: pathlib.Path) -> dict[str, tuple[dict, set]]:
    """{the LANE of a refresh, or the table of one of the HUB families: (what its source contract says of its rows, the
    (crate, module) pairs that export them)}. What it says is in one form, whichever file says it: without what is no row
    (REFRESH_SOURCE), and with the types of the table's columns, its key and how its export reads the land files."""
    rule = (json.loads(_read(platform, job_code_version.REBUILD_CONTRACT)).get("code_version") or {}).get("row_neutral") or {}
    tables = json.loads(_read(platform, TABLES))["contracts"]
    said = {(refresh["lane"], None): document for path in sorted(platform.glob(SOURCE_CONTRACTS))
            if (refresh := (document := json.loads(path.read_text(encoding="utf-8"))).get("silver_refresh"))}
    said |= {(table, HUB_EXPORT): document for table, document in _families(platform).items()}
    found = {}
    for (name, export), document in said.items():
        refresh = document["silver_refresh"]
        modules = {export} if export else arm_modules(platform, refresh["export"])
        form = job_code_version.without_row_neutral(document, rule, REFRESH_SOURCE)
        table = tables[refresh["table"]]
        form["types"] = {column["name"]: column["logical_type"] for column in table["columns"]}
        form["key"] = table["current_row_latest"]["key"]
        form |= _land_files(platform).get(refresh["export"], {})
        found[name] = (form, {HUB_EXPORT if each in HUB_LISTS else each for each in modules})
    return found


def by_table(lane: dict) -> bool:
    """Whether each table of `lane` has a version of its own: the HUB families' one lane, a source contract a table."""
    return lane.get("command") == REFRESH and lane["environment"][REFRESHED] == FAMILY


def _refreshed(platform: pathlib.Path, lane: dict) -> dict[str, tuple[dict, set]]:
    """What `lane` refreshes its tables from (_refreshes): every table's of the HUB families' lane, or the one its entry
    names (specs); nothing of another command."""
    if lane.get("command") != REFRESH:
        return {}
    every = _refreshes(platform)
    names = [lane["environment"][REFRESHED]] if not by_table(lane) else (
        [lane["table"]] if "table" in lane else sorted(_families(platform)))
    return {name: every[name] for name in names}


def _with_stages(platform: pathlib.Path, modules: set[tuple]) -> set[tuple]:
    """`modules` and the stage modules (a module named *_stage, a lane's rows) they name directly, but for one that
    declares its own CODE_VERSION: a shared stage counts by its declaration (parts), not its every byte."""
    found = set(modules)
    for crate, path in modules:
        for target in _module_targets(platform, crate, path):
            own = _module_file(platform, *target)
            if (target[1] and target[1][-1].endswith("_stage") and own is not None
                    and not _declared(platform, own)):
                found.add(target)
    return found


def entry(platform: pathlib.Path, lane: dict) -> set[tuple]:
    """The modules a lane resolves to: the engines of its dataset folders, else its BUILD's stage in the build registry,
    else its commands' dispatch arms with the stage modules they name (_with_stages)."""
    if "sections" in lane:
        return {SECTION_ENGINE}
    build = lane.get("environment", {}).get(SELECTOR)
    if folders := _folders(platform, lane):
        return {DATASET_ENGINES[SPLIT.search(_read(platform, f"{DATASETS}/{folder}/dataset.yaml"))[1]]
                for folder in folders}
    if build:
        stage = _kind_stages(platform).get(build)
        defining = _defining_module(platform, stage) if stage else None
        return {defining} if defining else _with_stages(platform, arm_modules(platform, build))
    files = lane.get("files", {})
    modules = set().union(*(exports for _, exports in _refreshed(platform, lane).values()))
    for command in filter(None, [lane["command"], files.get("command"), files.get("task", {}).get("command")]):
        try:
            modules |= _with_stages(platform, arm_modules(platform, command))
        except KeyError:
            if lane.get("task") or files.get("task"):
                continue  # a command of another image's task (the tile tools, task_lane.py)
            raise
    return modules


@functools.cache
def _declared(platform: pathlib.Path, path: str) -> re.Match | None:
    """The CODE_VERSION declaration in `path`, if any: read once, since every lane's reach asks again."""
    return DECLARED.search(_code(platform, path))


def parts(platform: pathlib.Path, lane: dict) -> dict:
    """What `lane`'s version digests: {"entry": files, "declared": {file: version}, "data": files, "source": what its
    source contracts say of its rows}."""
    return _parts(platform, json.dumps(lane, sort_keys=True))


@functools.cache
def _parts(platform: pathlib.Path, spec: str) -> dict:
    lane = json.loads(spec)
    modules = entry(platform, lane)
    entry_files = _folder_files(platform, lane)
    for crate, path in [] if entry_files else modules:
        own = _module_file(platform, crate, path)
        # A shared runner (not a stage) that declares its version (run-silver-refresh's, 34 lanes) counts by it, not by
        # every byte; a stage's bytes are its lanes' rows.
        if own is None or (path and path[-1].endswith("_stage")) or not _declared(platform, own):
            entry_files |= _with_children(platform, crate, path)
    declared = {}
    # The runner of every refresh names every export: a lane counts its own.
    exports = HUB_LISTS.union(*(exports for _, exports in _refreshes(platform).values())) \
        if lane.get("command") == REFRESH else set()
    for each in reach(platform, modules, frozenset(exports)):
        if (found := _declared(platform, each)):
            declared[each] = found.group(1)
    included = set()
    for each in entry_files | set(declared):
        directory = pathlib.PurePosixPath(each).parent
        for target in INCLUDED.findall(_read(platform, each)):
            resolved = (platform / directory / target).resolve()
            try:
                included.add(resolved.relative_to(platform.resolve()).as_posix())
            except ValueError:
                included.add(str(directory / target))
    data = sorted(path for path in lane.get("platform_files", {}).values() if not path.endswith(".rs"))
    return {"entry": sorted(entry_files | included), "declared": dict(sorted(declared.items())), "data": data,
            "source": [said for said, _ in _refreshed(platform, lane).values()]}


def rust_version(platform: pathlib.Path, lane: dict) -> str:
    """The digest of the Rust half of `parts`: each entry file's code (comments out), each declared version and what each
    source contract says. The
    data half is the lane's own files, digested where the lane runs (collect_lane.code_version), as the image has
    them. No place is in it: an entry file counts by its content alone (place_free) and a declaration by its module's
    Rust name within its crate (_rust_name), so moving a file, or a module to another crate, moves no lane's version
    (job_code_version, module docstring)."""
    found = parts(platform, lane)
    digest = hashlib.sha256()
    entries = []
    for each in found["entry"]:
        if not (platform / job_code_version.split(each)[0]).is_file():
            raise FileNotFoundError(f"{each}, an entry of a lane, is not in {platform}")
        # A contract it include_str!s counts without its row-neutral fields, as a lane's platform_files do.
        entries.append(hashlib.sha256(place_free(_code(platform, each), _our_names(platform)).encode()).hexdigest() if each.endswith(".rs")
                       else job_code_version._lane_digest(platform, each))
    entries += [hashlib.sha256(json.dumps(said, sort_keys=True, ensure_ascii=False).encode()).hexdigest()
                for said in found["source"]]
    for part in sorted(entries):
        digest.update(f"entry {part}\n".encode())
    for name, declared in sorted((_rust_name(platform, each), declared) for each, declared in found["declared"].items()):
        digest.update(f"declared {name}\0{declared}\n".encode())
    return digest.hexdigest()


def _rust_name(platform: pathlib.Path, path: str) -> str:
    """The Rust name of module file `path` within its crate (`crate::a::b`), which names its declaration in a version in
    place of its folder; the path itself for a file of no workspace crate."""
    for directory in _crate_names(platform).values():
        source = f"{directory}/src/"
        if path.startswith(source):
            segments = list(pathlib.PurePosixPath(path.removeprefix(source)).with_suffix("").parts)
            if segments and segments[-1] in ("lib", "main", "mod"):
                segments.pop()
            return "::".join(["crate", *segments])
    return path


# What a lane's entry carries at run time that its contract entry does not, which collect_lane.contract() copies in:
# the job's started_by (SSOT item 5: what starts a job is said once, by its definition) and the command's env_prefix
# (SSOT item 35, collect.command_env_prefixes), and its R2 prefixes, generated from the source contracts
# (config/collect-lane-prefixes.v1.json, SSOT item 35).
NOT_IN_THE_ENTRY = ("started_by", "env_prefix", "read_prefixes", "write_prefixes")


def spec_key(lane: dict) -> str:
    """A lane's key in the baked file: the digest of its contract entry as written (without NOT_IN_THE_ENTRY), so a
    synthetic lane (a test's) finds none and the lane Dagster reads finds the one the image baked. Its schedules count as
    declared, without the time collect_lane.contract placed."""
    entry = schedule.declared({key: value for key, value in lane.items() if key not in NOT_IN_THE_ENTRY})
    return hashlib.sha256(json.dumps(entry, sort_keys=True, separators=(",", ":")).encode()).hexdigest()


def fixture_files(platform: pathlib.Path, lane: dict) -> list[str]:
    """The expected-row fixtures of `lane`'s entry modules (and their child modules): the outputs its rows are held to.
    The lanes built from dataset folders share one engine and the fixtures beside it, so of those a lane's are the files
    named after its folders' tables. A document's section keeps its own in its folder's test cases."""
    if "sections" in lane:
        return sorted(path.relative_to(platform).as_posix() for folder in _folders(platform, lane) if "section" in lane
                      for path in (platform / DATASETS / folder).glob("tests/*/expect.jsonl"))
    files = set()
    for crate, path in entry(platform, lane):
        files |= _with_children(platform, crate, path)
    found = fixtures_beside(platform, files)
    tables = {pathlib.PurePosixPath(each).name.replace("-", "_") for each in _folders(platform, lane)}
    return [each for each in found if pathlib.PurePosixPath(each).stem in tables] if tables else found


def fixtures_beside(platform: pathlib.Path, modules: set[str]) -> list[str]:
    """The files under each module's `fixtures/` directory (`a.rs` -> `a/fixtures/`, `a/mod.rs` -> `a/fixtures/`):
    the rows its tests expect, as data (expect-test's `expect_file!` writes them there, `UPDATE_EXPECT=1`). Test code is
    not counted: editing or deleting a test that expects no rows moves no lane's outputs (coordinator 2026-12-16, W136)."""
    found = set()
    for each in modules:
        module = platform / each
        directory = module.parent if module.name == "mod.rs" else module.with_suffix("")
        if (directory / FIXTURES).is_dir():
            found |= {file.relative_to(platform).as_posix() for file in (directory / FIXTURES).rglob("*") if file.is_file()}
    return sorted(found)


def fixture_record(platform: pathlib.Path = PLATFORM_ROOT, of=None) -> dict:
    """{lane: {"fixtures": {fixture file: its digest}, "version": its Rust version}} for every lane with any, or for the
    lanes `of` alone: a change's base is read for the lanes that still stand."""
    record = {}
    for name, lane in sorted(specs(platform).items()):
        files = fixture_files(platform, lane) if of is None or name in of else []
        if files:
            record[name] = {"fixtures": {each: hashlib.sha256(_read(platform, each).encode()).hexdigest()
                                         for each in files},
                            "version": rust_version(platform, lane)}
    return record


def fixture_verdicts(was: dict, now: dict, platform: pathlib.Path = PLATFORM_ROOT) -> list[str]:
    """The lanes whose fixture outputs moved from `was` to `now` (two fixture_records) under one version: a change
    outside their entry moved their rows and raised no CODE_VERSION. Each names the declarations it reaches."""
    verdicts = []
    for name in sorted(set(was) & set(now)):
        # A fixture file that changed or came: a removed one holds no row any more (W143 2026-12-16: the deleted
        # host FLOOR cycle's tests moved all 34 lanes).
        held = was[name]["fixtures"]
        moved = any(held.get(each) != digest for each, digest in now[name]["fixtures"].items())
        if moved and was[name]["version"] == now[name]["version"]:
            declared = sorted(parts(platform, specs(platform)[name])["declared"])
            verdicts.append(f"{name}: its fixture outputs changed and its code version did not. Raise CODE_VERSION in "
                            f"the shared module whose change moved them (one of {', '.join(declared) or 'none yet'}), "
                            "or declare one in the module you changed")
    return verdicts


def tree_at(commit: str, into: pathlib.Path, platform: pathlib.Path = PLATFORM_ROOT) -> pathlib.Path:
    """The platform as it was at `commit`, under `into`: the base a change's verdicts compare with, read from git, so
    nothing is recorded in the tree to go stale."""
    # The whole platform, not a list of its folders: the base's lanes read the paths the base's own code names, which
    # a change that moves a folder no longer names. Run inside the platform, git archive holds paths relative to it.
    archive = subprocess.run(["git", "archive", "--format=tar", commit, "--", "."], cwd=platform, check=True,
                             capture_output=True).stdout
    with tarfile.open(fileobj=io.BytesIO(archive)) as tar:
        tar.extractall(into, filter="data")
    return into


def uncovered_stages(platform: pathlib.Path = PLATFORM_ROOT) -> list[str]:
    """The stage modules (*_stage.rs) and the modules declaring a CODE_VERSION that no lane counts. A change to one
    would move no lane's version and leave its old rows served, so CI refuses any (test_code_versions)."""
    counted = set()
    for lane in lanes(platform).values():
        found = parts(platform, lane)
        counted |= set(found["entry"]) | set(found["declared"])
    sources = sorted(path.relative_to(platform).as_posix() for folder in ("crates", "services")
                     for path in (platform / folder).rglob("*.rs"))
    return [source for source in sources if source not in counted and not TEST_FILE.search(source)
            and (source.endswith("_stage.rs") or _declared(platform, source))]


def lanes(platform: pathlib.Path) -> dict:
    return json.loads(_read(platform, CONTRACT))["collect"]["lanes"]


def specs(platform: pathlib.Path) -> dict:
    """{name: its entry} of all that has a version: every contract lane and, as `<lane>/<section>`, each section of a
    document a lane makes, an asset of its own (collect_lane.asset_code_version): the lane's entry naming it `section`.
    Each table of the HUB families' lane likewise, as `table`."""
    found = dict(lanes(platform))
    for name, lane in lanes(platform).items():
        for folder in _folders(platform, lane) if "sections" in lane else ():
            section = pathlib.PurePosixPath(folder).name
            found[f"{name}/{section}"] = {**lane, "section": section}
        for table in _families(platform) if by_table(lane) else ():
            found[f"{name}/{table}"] = {**lane, "table": table}
    return found


def computed(platform: pathlib.Path = PLATFORM_ROOT) -> dict:
    """{"lanes": {name: {"rust_version", **parts}}, "by_spec": {spec_key: rust_version}} for all of `specs`."""
    every = specs(platform)
    found = {name: {"rust_version": rust_version(platform, lane), **parts(platform, lane)}
             for name, lane in sorted(every.items())}
    return {"lanes": found, "by_spec": {spec_key(lane): found[name]["rust_version"] for name, lane in every.items()}}


@functools.cache
def _baked() -> dict:
    return json.loads(BAKED.read_text(encoding="utf-8"))["by_spec"]


def of(lane: dict) -> str:
    """`lane`'s Rust version: the one the release image baked (BAKED), else computed from this tree where its Rust
    sources are (CI, a laptop). An image with neither fails here and starts no lane without its version."""
    if BAKED.is_file() and (found := _baked().get(spec_key(lane))) is not None:
        return found
    if not (PLATFORM_ROOT / MAIN).is_file():
        raise FileNotFoundError(f"{BAKED} has no version of this lane and {MAIN} is not here to compute it from "
                                "")
    return rust_version(PLATFORM_ROOT, lane)


def main(argv: list[str]) -> int:
    if len(argv) == 2 and argv[0] == "--write":
        pathlib.Path(argv[1]).write_text(json.dumps(computed(), indent=1, sort_keys=True) + "\n", encoding="utf-8")
        return 0
    if len(argv) == 2 and argv[0] == "--explain":
        lane = specs(PLATFORM_ROOT).get(argv[1])
        if lane is None:
            print(f"code_versions: {argv[1]} is no lane of {CONTRACT}", file=sys.stderr)
            return 64
        print(json.dumps({"rust_version": rust_version(PLATFORM_ROOT, lane), **parts(PLATFORM_ROOT, lane)}, indent=1))
        return 0
    print("usage: code_versions.py --write <path> | --explain <lane>", file=sys.stderr)
    return 64


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
