#!/usr/bin/env python3
"""The Cloudflare Workers' deploy (root ADR-0175), from GitHub Actions since root ADR-0637.

`worker_autodeploy.py ci` is cloudflare-apply.yml's workers job (run_ci): the same deploy per Worker (Deploy.run) from
the release's checkout, deciding what to deploy by the commit production's version was uploaded from. On the host,
main() is off; what follows describes the host's run(), which goes once that release is live.

foundation-autodeploy.sh starts foundation-worker-autodeploy.service (this program, as root) after it
deployed a commit and on every tick that finds the host already on main's head. Each run:

- does nothing while /etc/foundation-platform/autodeploy.off or worker-autodeploy.off exists, or
  while the account token's file (the runtime-secrets contract's cloudflare-deploy group) does not
  exist: until the owner places it, Workers are deployed by hand as before;
- deploys only from the control checkout of the commit the host runs (root ADR-0159 §3), and waits
  while the two differ (a deploy is under way or failed);
- deploys exactly the Workers config/worker-deploys.contract.json lists, and of those only the ones
  whose inputs changed since their last deploy here (the first run deploys all); a Worker whose
  Wrangler config names a Worker other than its gateway block's is refused before anything runs;
- refuses with exit 78 before any side effect when the host is half configured (the token file
  lacks a name or is open to others, a by-PNU lane's monitor file is missing; a pack-only lane's
  missing file means it is not cut over yet, and its smoke is the capabilities read alone);
- per by-PNU Worker, before anything is uploaded: can-i-deploy (root ADR-0336) — the new version
  must read every major of a registered subject that the serving version says it reads (Deploy.can_i_deploy);
- per Worker: dependencies from the lockfile, D1 migrations when the entry has them, then for the
  preview Worker (when the gateway has one) and then production: upload a version, refuse it unless
  it carries every variable and secret the version serving now has (keep_vars inherits them from the
  latest upload, which need not be the one serving), move 100% to it, apply the config's routes,
  and hold it to the smoke (for a by-PNU Worker: capabilities, the edge probe's GET-twice reads of
  every lane it serves and its media, root ADR-0327, then the lane's serving monitor); a smoke that
  fails moves 100% back to the version that served before.
  A listed Worker the account lacks is first created by `wrangler deploy` in its turn (root
  ADR-0196); a monitor whose only breach is its p95 is weighed against the other hostname on the
  same sample instead of blocking outright (held_to_monitor).

A Worker that fails is tried again on later ticks while it is behind, at most the contract's
attempts_per_change times for the same inputs and the same deployer files (TOOL_FILES); each failure exits 1 once so the unit's OnFailure
reports it. A refusal is reported once until its reason changes. Every version id is logged.
"""

from __future__ import annotations

import dataclasses
import fcntl
import hashlib
import json
import os
import pathlib
import re
import secrets
import shutil
import stat
import string
import subprocess
import sys
import tempfile
import time
from typing import Any

PLATFORM = "platforms/foundation-platform"
CREDENTIAL_GROUP = "cloudflare-deploy"
# The token goes by the name derived from its Cloudflare name (root ADR-0247); worker-wrangler.sh hands it to
# wrangler as CLOUDFLARE_API_TOKEN, the one name wrangler reads.
CREDENTIAL_NAMES = ("FOUNDATION_PLATFORM_WORKERS_WRITER_TOKEN", "CLOUDFLARE_ACCOUNT_ID")
VERSION_ID = re.compile(r"Version ID:\s*([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})")
# Cloudflare's answer for a script the account does not have (2026-10-12, the unit-price Worker).
WORKER_ABSENT = "[code: 10007]"
VARIABLE_TYPES = ("plain_text", "json")
SECRET_TYPES = ("secret_text", "secret_key")
WRANGLER = pathlib.Path(__file__).resolve().parent / "worker-wrangler.sh"
# What decides how a Worker is deployed, and whether its smoke passes, under the platform directory
# of the control checkout. The by-PNU smoke is the release's serving monitor (the script and the
# publisher code that reads the served documents): on 2026-10-19 the monitor refused a served
# generation the release had not baked yet, the parcel gateway gave up after three attempts, and the
# monitor's fix (#803) changed neither the Worker's inputs nor the deployer, so nothing retried.
TOOL_FILES = ("scripts/deploy/worker_autodeploy.py", "scripts/deploy/worker-wrangler.sh",
              "config/worker-deploys.contract.json", "scripts/ops/by-pnu-serving-monitor.sh",
              "scripts/ops/by-pnu-edge-probe.py", "scripts/schema_registry.py",
              "crates/publisher/foundation-publisher-by-pnu/src", "crates/publisher/foundation-publisher-core/src")


@dataclasses.dataclass(frozen=True)
class Host:
    """Where things are. Fixed on the host (main() takes no paths); the tests point it at a fixture."""

    control_root: pathlib.Path = pathlib.Path("/opt/perfectory-control/current")
    release_root: pathlib.Path = pathlib.Path("/opt/foundation-platform")
    state: pathlib.Path = pathlib.Path("/data/foundation-platform/worker-autodeploy")
    # The workspaces and the package managers' cache, on the root SSD (the unit's CacheDirectory=).
    # /data is one spinning disk that every job and Docker itself read: on 2026-11-19 the six Workers
    # of 526aec30 took 82 min there, each install fetching pnpm and every package again into a
    # workspace the run before had deleted, and the host deploy of the next commit waited for it.
    work: pathlib.Path = pathlib.Path("/var/cache/foundation-worker-autodeploy")
    off_switches: tuple[pathlib.Path, ...] = (
        pathlib.Path("/etc/foundation-platform/autodeploy.off"),
        pathlib.Path("/etc/foundation-platform/worker-autodeploy.off"),
    )
    credential_uid: int = 0
    workspace_owner: str = "65534:65534"
    poll_tries: int = 24
    poll_seconds: float = 5.0


class Refused(Exception):
    """The host or the tree cannot be deployed from; nothing was done. Carries the exit status."""

    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status


class Failed(Exception):
    """One Worker's deploy did not complete."""


def log(message: str) -> None:
    print(f"worker-autodeploy: {message}", flush=True)


# --- contracts ---------------------------------------------------------------------------------


@dataclasses.dataclass
class Target:
    """The production Worker or its preview."""

    label: str  # "production" | "preview"
    env: str | None  # the Wrangler env, None for production
    name: str
    hostname: str
    declared_vars: frozenset[str]
    has_routes: bool


@dataclasses.dataclass
class Worker:
    id: str
    gateway: dict[str, Any]
    service_dir: str
    wrangler_config: str
    inputs: list[str]
    smoke: dict[str, Any]
    d1_database: str | None
    targets: list[Target]  # preview first when there is one
    # A by-PNU smoke runs the lane's serving monitor; off only for a pack-only lane not cut over yet.
    monitor: bool = True
    # A lane of `by_pnu_lanes` born pack-only (root ADR-0190): its first publish is its cut-over, so
    # it may deploy before its monitor file exists. The parcel and building lanes are pack-only too
    # (ADR-0274) but were cut over long ago: a missing monitor file there is a refusal.
    born_pack_only: bool = False
    # How much slower than the hostname it is compared with a version may read the sample (held_to_monitor).
    latency_ratio: float = 1.0
    # The registered subjects (root ADR-0336) the lanes this Worker serves own, with the majors this
    # tree's registry lists: what the new version reads (it bundles the same file).
    document_schemas: dict[str, list[int]] = dataclasses.field(default_factory=dict)
    # The secrets the CI deploy mints for this Worker, by binding (CiDeploy.mint).
    minted: dict[str, Minted] = dataclasses.field(default_factory=dict)


@dataclasses.dataclass(frozen=True)
class Minted:
    """A source slot the Workers deploy mints and sets as one of a Worker's secrets (config/aws-platform.contract.json
    collect.minted_source_secrets, W135): the lanes that name the slot present the value to that Worker."""

    binding: str
    slot: str
    length: int
    region: str


def minted_secrets(platform: pathlib.Path, gateway_id: str, block: dict[str, Any]) -> dict[str, Minted]:
    """The minted slots whose gateway is `gateway_id`, by the binding its block's field names."""

    contract = json.loads((platform / "config/aws-platform.contract.json").read_text(encoding="utf-8"))
    collect = contract["collect"]
    minted = {}
    for name, entry in sorted(collect.get("minted_source_secrets", {}).items()):
        if entry["gateway"] != gateway_id:
            continue
        binding = block.get(entry["binding"])
        if not binding:
            raise Refused(65, f"{gateway_id}: the minted slot {name} names the binding field {entry['binding']!r}, "
                              f"which the gateway block lacks")
        minted[binding] = Minted(binding=binding, slot=f"{contract['tags']['project']}/source/{collect['source_secrets'][name]}",
                                 length=int(entry["length"]), region=contract["region"])
    return minted


def schema_registry_module():
    """scripts/schema_registry.py of the tree this deployer runs from."""

    return script_module("schema_registry", "schema_registry.py")


def script_module(name: str, relative: str):
    """A script under scripts/ of the tree this deployer runs from, as a module."""

    import importlib.util  # noqa: PLC0415

    spec = importlib.util.spec_from_file_location(name, pathlib.Path(__file__).resolve().parents[1] / relative)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def served_document_schemas(platform: pathlib.Path, gateways: dict[str, Any], gateway: str) -> dict[str, list[int]]:
    """The registered subjects of the lanes a gateway block serves: its own (`parcel_by_pnu_gateway`
    is the parcel lane, `by_pnu_lanes.<lane>` that lane) and every kind line naming it as its host."""

    own = gateway.removeprefix("by_pnu_lanes.").removesuffix("_by_pnu_gateway")
    lanes = [own, *(lane for lane, entry in gateways.get("by_pnu_lanes", {}).items() if entry.get("host") == gateway)]
    registry = json.loads((platform / "contracts/schema-registry/registry.json").read_text(encoding="utf-8"))
    return {entry["subject"]: sorted({revision["major"] for revision in entry["revisions"]})
            for entry in registry["subjects"] if entry["owner"].get("lane") in lanes}


def _pointer(block: dict[str, Any], dotted: str) -> Any:
    value: Any = block
    for part in dotted.split("."):
        if not isinstance(value, dict) or part not in value:
            raise Refused(65, f"the gateway block has no {dotted}")
        value = value[part]
    return value


def _target(label: str, env: str | None, section: dict[str, Any], name: str, hostname: str) -> Target:
    vars_ = section.get("vars") or {}
    return Target(label=label, env=env, name=name, hostname=hostname, declared_vars=frozenset(vars_),
                  has_routes=bool(section.get("routes") or section.get("route")))


def front_door_origins(platform: pathlib.Path) -> dict[str, str]:
    """The origin hostname of each gateway with a front door (config/cdn-front-door.contract.json):
    always one of the Worker's custom domains, whichever way the door's answered_by points."""

    doors = json.loads((platform / "config/cdn-front-door.contract.json").read_text(encoding="utf-8"))["doors"]
    return {door["gateway"]: door["origin_hostname"] for door in doors.values() if "gateway" in door}


def load_workers(tree: pathlib.Path, minting: bool = False) -> tuple[list[Worker], int]:
    """The listed Workers, each checked against its gateway block and its Wrangler config; with `minting` (the CI
    deploy, the one that mints), each with its minted secrets."""

    platform = tree / PLATFORM
    contract = json.loads((platform / "config/worker-deploys.contract.json").read_text(encoding="utf-8"))
    gateways = json.loads((platform / "config/r2-connections.contract.json").read_text(encoding="utf-8"))
    origins = front_door_origins(platform)
    workers = []
    for entry in contract["workers"]:
        # A top-level gateway block, or a dotted path into one (`by_pnu_lanes.<lane>`, root ADR-0190).
        try:
            block = _pointer(gateways, entry["gateway"])
        except Refused:
            block = None
        if not isinstance(block, dict) or not block.get("worker_name"):
            raise Refused(65, f"{entry['id']}: no gateway block {entry['gateway']!r} with a worker_name")
        config_path = platform / entry["service_dir"] / entry["wrangler_config"]
        try:
            config = json.loads(config_path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as error:
            raise Refused(65, f"{entry['id']}: cannot read {entry['service_dir']}/{entry['wrangler_config']}: {error}") from error
        # The one rule that keeps the account's other scripts out of reach: a config deploys the
        # Worker its gateway block names, and nothing else.
        if config.get("name") != block["worker_name"]:
            raise Refused(65, f"{entry['id']}: {entry['wrangler_config']} deploys {config.get('name')!r}, "
                              f"not the contract's {block['worker_name']!r}")
        # A gateway behind the Seoul front door (root ADR-0461) is read on its origin hostname: the
        # public one may be CloudFront, which answers from its cache and passes no version pin.
        hostname = origins.get(entry["gateway"]) or block.get("public_hostname") or entry["smoke"].get("hostname")
        if not hostname:
            raise Refused(65, f"{entry['id']}: neither the gateway block nor the smoke names a hostname")
        targets = []
        if entry.get("preview"):
            preview = _pointer(block, entry["preview"])
            env = preview["wrangler_env"]
            section = (config.get("env") or {}).get(env)
            if not isinstance(section, dict) or section.get("name") != preview["worker_name"]:
                raise Refused(65, f"{entry['id']}: {entry['wrangler_config']} env {env!r} does not deploy "
                                  f"{preview['worker_name']!r}")
            targets.append(_target("preview", env, section, preview["worker_name"], preview["public_hostname"]))
        targets.append(_target("production", None, config, block["worker_name"], hostname))
        d1 = None
        if entry.get("d1_migrations"):
            d1 = block.get("d1_database_name")
            if not d1:
                raise Refused(65, f"{entry['id']}: d1_migrations without the gateway's d1_database_name")
        workers.append(Worker(id=entry["id"], gateway=block, service_dir=entry["service_dir"],
                              wrangler_config=entry["wrangler_config"], inputs=list(entry["inputs"]),
                              smoke=entry["smoke"], d1_database=d1, targets=targets,
                              born_pack_only=entry["gateway"].startswith("by_pnu_lanes.")
                              and block.get("pack_only") is True,
                              latency_ratio=float(contract["monitor_latency"]["ratio_to_compared_hostname"]),
                              document_schemas=served_document_schemas(platform, gateways, entry["gateway"])
                              if entry["smoke"]["kind"] == "by-pnu" else {},
                              minted=minted_secrets(platform, entry["gateway"], block) if minting else {}))
    return workers, int(contract["attempts_per_change"])


def fingerprint(tree: pathlib.Path, inputs: list[str]) -> str:
    """The bytes a Worker is made of: every file under its inputs, by path. Markdown is prose about
    the Worker, not the Worker, so a README edit does not deploy it."""

    return platform_fingerprint(tree / PLATFORM, inputs)


def platform_fingerprint(platform: pathlib.Path, inputs: list[str]) -> str:
    """The same digest over a Foundation Platform tree itself, as a release is (deploy_steps.py)."""

    digest = hashlib.sha256()
    for relative, file_digest in input_digests(platform, inputs):
        digest.update(relative.encode() + b"\0")
        digest.update(file_digest)
    return digest.hexdigest()


def input_digests(platform: pathlib.Path, inputs: list[str], missing_ok: bool = False) -> list[tuple[str, bytes]]:
    """Each file under the inputs, by its path in the tree, with its sha256; the one definition of
    which files an input is (release_changes.py compares two trees with it, missing_ok)."""

    found = []
    for item in sorted(inputs):
        root = platform / item
        files = [root] if root.is_file() else sorted(
            path for path in root.rglob("*") if path.is_file() and path.suffix != ".md")
        if not files or not root.exists():
            if missing_ok:
                continue
            raise Refused(65, f"input {item} does not exist in {platform}")
        found += [(path.relative_to(platform).as_posix(), hashlib.sha256(path.read_bytes()).digest()) for path in files]
    return found


def credential_path(tree: pathlib.Path) -> pathlib.Path:
    secrets = json.loads((tree / PLATFORM / "config/runtime-secrets.contract.json").read_text(encoding="utf-8"))
    return pathlib.Path(next(g["path"] for g in secrets["groups"] if g["name"] == CREDENTIAL_GROUP))


def monitor_file(tree: pathlib.Path, lane: str) -> pathlib.Path:
    secrets = json.loads((tree / PLATFORM / "config/runtime-secrets.contract.json").read_text(encoding="utf-8"))
    return pathlib.Path(next(g["path"] for g in secrets["groups"] if g["name"] == f"{lane}-serving-monitor"))


# --- the host's state --------------------------------------------------------------------------


def read_json(path: pathlib.Path) -> dict[str, Any] | None:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        return None


def write_json(path: pathlib.Path, value: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n", encoding="utf-8")
    temporary.replace(path)


def names_in(path: pathlib.Path) -> set[str]:
    return set(re.findall(r"^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)=", path.read_text(encoding="utf-8"), re.MULTILINE))


def check_credential(host: Host, path: pathlib.Path) -> None:
    """The token file is complete, root's alone, and loaded by the unit. Names only."""

    info = path.stat()
    if not stat.S_ISREG(info.st_mode) or info.st_uid != host.credential_uid or stat.S_IMODE(info.st_mode) & 0o077:
        raise Refused(78, f"{path} must be a regular file owned by root with mode 0600 "
                          f"(it is {stat.S_IMODE(info.st_mode):04o}, uid {info.st_uid})")
    missing = [name for name in CREDENTIAL_NAMES if name not in names_in(path)]
    if missing:
        raise Refused(78, f"{path} does not hold {', '.join(missing)}")
    unloaded = [name for name in CREDENTIAL_NAMES if not os.environ.get(name)]
    if unloaded:
        raise Refused(78, f"{', '.join(unloaded)} are not in this process's environment; run it as "
                          f"foundation-worker-autodeploy.service, whose EnvironmentFile loads {path}")


def latency_only(report: dict[str, Any]) -> bool:
    """Every PNU answered with the document the lane serves; only the p95 can have failed."""

    return (report["answered"] == report["pnus"] and not report["failures"]
            and not report["drifted_from_served"])


def breach(report: dict[str, Any]) -> str:
    return (f"{len(report['failures'])} failures, {report['pnus'] - report['answered']} unanswered, "
            f"{len(report['drifted_from_served'])} drifted from what the lane serves, "
            f"p95 {report['latency_ms']['p95']:.0f} ms "
            f"(bound {report['latency_p95_max_ms']:.0f} ms)")


# --- commands ----------------------------------------------------------------------------------


def command(args: list[str], check: bool = True, cwd: pathlib.Path | None = None,
            env: dict[str, str] | None = None, input: str | None = None) -> subprocess.CompletedProcess[str]:
    # `input` goes to the command's stdin and never into a message: a minted value travels there (CiDeploy.mint).
    result = subprocess.run(args, capture_output=True, text=True, check=False, cwd=cwd, env=env, input=input)
    if check and result.returncode != 0:
        tail = (result.stdout + result.stderr).strip().splitlines()[-20:]
        raise Failed(f"{' '.join(args[:6])}... exited {result.returncode}:\n  " + "\n  ".join(tail))
    return result


# The edge probe's unit: its environment files name each lane's gate sample, and nothing secret.
PROBE_UNIT = "foundation-by-pnu-edge-probe.service"


def unit_environment(unit: str) -> list[str]:
    """`-p EnvironmentFile=...` for each file the installed unit loads, an optional one marked so."""

    shown = command(["systemctl", "show", "-p", "EnvironmentFiles", "--value", unit]).stdout
    files = [("" if ignore == "no" else "-") + path
             for path, ignore in re.findall(r"(/\S+) \(ignore_errors=(yes|no)\)", shown)]
    if not files:
        raise Failed(f"{unit} names no environment files; is it installed?")
    return [item for path in files for item in ("-p", f"EnvironmentFile={path}")]


class Deploy:
    """One Worker's deploy from one workspace."""

    def __init__(self, host: Host, worker: Worker, commit: str, workspace: pathlib.Path,
                 release: pathlib.Path | None = None):
        self.host, self.worker, self.commit, self.workspace = host, worker, commit, workspace
        # The release the run started from (run_locked pins it): the host deploy may move `current` meanwhile.
        self.release = release or (host.release_root / "current").resolve()
        self.service = f"{PLATFORM}/{worker.service_dir}"
        # The config Wrangler is given; resolve_d1_ids() swaps in a derived copy in the workspace.
        self.config = worker.wrangler_config

    def wrangler(self, *args: str, target: Target | None = None, check: bool = True) -> subprocess.CompletedProcess[str]:
        env = ["--env", target.env] if target is not None and target.env else []
        return command(["bash", str(WRANGLER), str(self.workspace), str(tool_cache(self.host)), self.service, "wrangler", *args,
                        "--config", self.config, *env], check=check)

    def resolve_d1_ids(self) -> None:
        """The repository's config names its D1 databases without a database_id (Wrangler created
        them; the rendered config and its test keep the id out of the repository), and remote D1
        operations need it (2026-10-10, the first run: "missing a database_id"). Each id is looked up
        by database_name in the account and written into a derived config in this workspace only,
        after `config:check` has held the rendered copy to the contract."""

        rendered = self.workspace / self.service / self.worker.wrangler_config
        config = json.loads(rendered.read_text(encoding="utf-8"))
        sections = [config, *[s for s in (config.get("env") or {}).values() if isinstance(s, dict)]]
        missing = [d for s in sections for d in s.get("d1_databases") or [] if not d.get("database_id")]
        if not missing:
            return
        out = self.wrangler("d1", "list", "--json").stdout
        try:
            listed = json.loads(out[out.index("["):])
        except ValueError as error:
            raise Failed(f"cannot read the account's D1 databases: {error}") from error
        for database in missing:
            name = database.get("database_name")
            ids = [d.get("uuid") for d in listed if isinstance(d, dict) and d.get("name") == name]
            if len(ids) != 1 or not ids[0]:
                raise Failed(f"D1 database {name!r}: the account has {len(ids)} databases of that name, "
                             f"not one; nothing was migrated or uploaded")
            database["database_id"] = ids[0]
            log(f"{self.worker.id}: D1 database {name} resolved by name for this deploy")
        derived = rendered.with_name(f"autodeploy.{self.worker.wrangler_config}")
        derived.write_text(json.dumps(config, indent=2) + "\n", encoding="utf-8")
        self.config = derived.name

    def serving(self, target: Target) -> str | None:
        """The one version at 100% now, or None when the account has no Worker of that name yet. A
        split (an operator's canary) is not ours to move."""

        try:
            out = self.wrangler("deployments", "status", "--name", target.name, "--json", target=target).stdout
        except Failed as failure:
            if WORKER_ABSENT in str(failure):
                return None
            raise
        try:
            versions = json.loads(out[out.index("{"):])["versions"]
        except (ValueError, KeyError) as error:
            raise Failed(f"{target.name}: cannot read its deployment: {error}") from error
        full = [v["version_id"] for v in versions if v.get("percentage") == 100]
        if len(versions) != 1 or len(full) != 1:
            raise Failed(f"{target.name}: traffic is split across {len(versions)} versions (a canary under way?); "
                         f"not deploying over it")
        return full[0]

    def bindings(self, target: Target, version: str) -> dict[str, tuple[str, str]]:
        out = self.wrangler("versions", "view", version, "--name", target.name, "--json", target=target).stdout
        try:
            found = json.loads(out[out.index("{"):])["resources"]["bindings"]
        except (ValueError, KeyError) as error:
            raise Failed(f"{target.name}: cannot read the bindings of {version}: {error}") from error
        return {b["name"]: (b["type"], json.dumps(b.get("text", b.get("json")), sort_keys=True)) for b in found}

    def same_settings(self, target: Target, before: str, after: str) -> None:
        """Every variable and secret `before` serves with is on `after`, unchanged, unless the config
        sets it. Names only in what it says."""

        old, new = self.bindings(target, before), self.bindings(target, after)
        problems = []
        for name, (kind, value) in sorted(old.items()):
            if kind in SECRET_TYPES and new.get(name, ("",))[0] != kind:
                problems.append(f"secret {name} is missing")
            elif kind in VARIABLE_TYPES and name not in target.declared_vars and new.get(name) != (kind, value):
                problems.append(f"variable {name} is {'missing' if name not in new else 'different'}")
        for name, (kind, _) in sorted(new.items()):
            if kind in VARIABLE_TYPES and name not in old and name not in target.declared_vars:
                problems.append(f"variable {name} is new and not in the config")
        if problems:
            raise Failed(f"{target.name}: the uploaded version {after} does not keep what {before} serves with "
                         f"({'; '.join(problems)}); it was not deployed")

    def upload(self, target: Target, message: str | None = None) -> str:
        out = self.wrangler("versions", "upload", "--message", message or f"autodeploy {self.commit}",
                            "--tag", self.commit[:12], target=target)
        found = VERSION_ID.findall(out.stdout + out.stderr)
        if not found:
            raise Failed(f"{target.name}: the upload printed no version id; nothing was deployed")
        return found[-1]

    def create(self, target: Target) -> str:
        """A listed Worker the account does not have yet: `wrangler deploy` creates the script with
        the config's routes and custom domains (`versions upload` cannot). The version it serves is
        then the one a failed smoke rolls back to; it carries no secret, so the config must not need one."""

        self.wrangler("deploy", "--message", f"autodeploy {self.commit} (first deploy)", target=target)
        created = self.serving(target)
        if created is None:
            raise Failed(f"{target.name}: still absent after its first deploy")
        log(f"{self.worker.id}: {target.label} {target.name} did not exist; created at {created}")
        return created

    def move(self, target: Target, version: str, message: str) -> None:
        self.wrangler("versions", "deploy", f"{version}@100%", "--name", target.name, "--yes",
                      "--message", message, target=target)

    # -- smoke --

    def answer(self, url: str) -> tuple[int, dict[str, str]]:
        result = command(["curl", "-sS", "-o", "/dev/null", "-D", "-", "--max-time", "20",
                          "-H", "Cache-Control: no-cache", url], check=False)
        status, headers = 0, {}
        for line in result.stdout.splitlines():
            match = re.match(r"^HTTP/\S+\s+(\d{3})", line)
            if match:
                status, headers = int(match.group(1)), {}
            elif ":" in line:
                key, _, value = line.partition(":")
                headers[key.strip().lower()] = value.strip()
        return status, headers

    def capabilities(self, hostname: str) -> dict[str, Any] | None:
        """The capabilities answer of the version serving `hostname`, `None` when it gives none."""

        url = f"https://{hostname}{self.worker.gateway['request_path']['capabilities']}"
        result = command(["curl", "-sS", "--fail", "--max-time", "20", "-H", "Cache-Control: no-cache", url], check=False)
        try:
            answer = json.loads(result.stdout) if result.returncode == 0 else None
        except json.JSONDecodeError:
            answer = None
        return answer if isinstance(answer, dict) else None

    def can_i_deploy(self) -> None:
        """Pact's can-i-deploy for the documents the Worker serves (root ADR-0336), before anything
        is uploaded. The publisher publishes a registered subject's major only after the serving
        version says it reads it, so the served documents are of majors that version reads: the new
        one must read each of them too, or every request of the lane becomes a 503 until the smoke
        rolls it back. The serving version's answer is the deployed record; one built before the
        registry names no majors and is not compared."""

        if not self.worker.document_schemas:
            return
        production = self.worker.targets[-1]
        answer = self.capabilities(production.hostname)
        deployed = (answer or {}).get("document_schemas")
        if not isinstance(deployed, dict):
            log(f"{self.worker.id}: {production.hostname} names no document schemas it reads; nothing to compare")
            return
        registry = schema_registry_module()
        mine = {"document_schemas": self.worker.document_schemas}
        refusals = [why for subject, majors in deployed.items() if subject in self.worker.document_schemas
                    for major in majors
                    for why in registry.can_i_deploy(registry.load(self.workspace / PLATFORM), subject, major,
                                                     {"the new version": mine})]
        if refusals:
            raise Failed(f"can-i-deploy: {production.hostname} serves documents the new version cannot read: "
                         + "; ".join(refusals))
        log(f"{self.worker.id}: can-i-deploy: the new version reads every major {production.hostname} reads")

    def wait_for(self, url: str, accept, what: str) -> None:
        seen = None
        for attempt in range(self.host.poll_tries):
            status, headers = self.answer(url)
            seen = (status, headers)
            if accept(status, headers):
                return
            if attempt + 1 < self.host.poll_tries:
                time.sleep(self.host.poll_seconds)
        raise Failed(f"{url} never answered {what} (last: {seen[0] if seen else 'nothing'})")

    def smoke(self, target: Target, version: str) -> None:
        if self.serving(target) != version:
            raise Failed(f"{target.name}: {version} is not the version at 100% after the deploy")
        smoke = self.worker.smoke
        if smoke["kind"] == "by-pnu":
            header = self.worker.gateway["version_header"].lower()
            url = f"https://{target.hostname}{self.worker.gateway['request_path']['capabilities']}"
            self.wait_for(url, lambda status, headers: status == 200 and headers.get(header) == version,
                          f"200 from {version}")
            if self.worker.monitor:
                self.probed(smoke["lane"], target)
                self.held_to_monitor(smoke["lane"], target)
        else:
            url = f"https://{target.hostname}{smoke['path']}"
            self.wait_for(url, lambda status, _: status == smoke["status"], str(smoke["status"]))
        log(f"{self.worker.id}: {target.label} {target.name} passed its smoke on {version}")

    def held_to_monitor(self, lane: str, target: Target) -> None:
        """A failure or a drifted document blocks the version. A p95 above the lane's bound alone
        blocks it only when it is the version's doing: the live hostname's latency moves with the
        edge's routing and R2's temperature (root ADR-0154), so the sample is read again from a
        hostname the version did not change — the one still serving the version before for the
        preview, the preview already held to it for production — and then from this one, both warm,
        and this one may be at most the contract's ratio slower."""

        first = self.monitor(lane, target.hostname)
        if first["passed"]:
            return
        if not latency_only(first):
            raise Failed(f"the monitor of {target.hostname} found {breach(first)}")
        reference = next((t for t in self.worker.targets if t is not target), None)
        if reference is None:
            raise Failed(f"the monitor of {target.hostname} found {breach(first)}, and no other hostname to compare")
        baseline = self.monitor(lane, reference.hostname)
        again = self.monitor(lane, target.hostname)
        if not again["passed"] and not latency_only(again):
            raise Failed(f"the monitor of {target.hostname}, read again, found {breach(again)}")
        bound = again["latency_p95_max_ms"]
        limit = max(bound, self.worker.latency_ratio * baseline["latency_ms"]["p95"])
        if again["latency_ms"]["p95"] > limit:
            raise Failed(f"{target.hostname} reads the sample at p95 {again['latency_ms']['p95']:.0f} ms against "
                         f"{reference.hostname}'s {baseline['latency_ms']['p95']:.0f} ms (limit {limit:.0f} ms): "
                         f"slower than the hostname it is compared with")
        log(f"{self.worker.id}: {target.label} {target.name}: p95 {first['latency_ms']['p95']:.0f} ms was above the "
            f"bound of {bound:.0f} ms, but read again it is {again['latency_ms']['p95']:.0f} ms against "
            f"{reference.hostname}'s {baseline['latency_ms']['p95']:.0f} ms on the same sample: not this version's doing")

    def probed(self, lane: str, target: Target) -> None:
        """The quarter-hourly edge probe (root ADR-0327) pointed at this hostname: every lane the
        Worker serves read with GET twice, a document each and, on the parcel edge, a blob. HEAD and
        a single read miss the edge copy's path: 2026-10-29 every cached photo answered 500."""

        result = command(self.probe_command(lane, target), check=False)
        if result.returncode != 0:
            tail = (result.stdout + result.stderr).strip().splitlines()[-20:]
            raise Failed(f"the edge probe of {target.hostname} failed (exit {result.returncode}):\n  " + "\n  ".join(tail))
        log(f"{self.worker.id}: {target.label} {target.name} passed the edge probe")

    def probe_command(self, lane: str, target: Target) -> list[str]:
        return ["systemd-run", "--wait", "--collect", "--pipe", "--quiet", "-p", "User=foundation-platform",
                "-p", f"WorkingDirectory={self.release}", *unit_environment(PROBE_UNIT), "python3", "-I",
                str(self.release / "scripts/ops/by-pnu-edge-probe.py"), "--base-url", f"https://{target.hostname}", lane]

    def monitor(self, lane: str, hostname: str) -> dict[str, Any]:
        """The lane's hourly serving monitor, pointed at this hostname, with its unit's files; its report."""

        prefix = f"FOUNDATION_PLATFORM_{lane.upper().replace('-', '_')}_BY_PNU_SERVING"
        with tempfile.TemporaryDirectory(prefix="worker-autodeploy-monitor-") as directory:
            command(["chown", "foundation-platform", directory])
            report = pathlib.Path(directory) / "report.json"
            result = command(["systemd-run", "--wait", "--collect", "--pipe", "--quiet", "-p", "User=foundation-platform",
                              "-p", f"WorkingDirectory={self.release}",
                              *unit_environment(f"foundation-by-pnu-serving-monitor@{lane}.service"),
                              "-E", f"{prefix}_MONITOR_BASE_URL=https://{hostname}",
                              "-E", f"{prefix}_MONITOR_REPORT_PATH={report}",
                              str(self.release / "scripts/ops/by-pnu-serving-monitor.sh"), lane],
                             check=False)
            if not report.exists():
                # It stopped before it read anything (inputs, the manifest): a failure, whatever its status.
                tail = (result.stdout + result.stderr).strip().splitlines()[-20:]
                raise Failed(f"the monitor of {hostname} wrote no report (exit {result.returncode}):\n  " + "\n  ".join(tail))
            return json.loads(report.read_text(encoding="utf-8"))

    # -- the whole deploy --

    def install(self) -> None:
        command(["bash", str(WRANGLER), str(self.workspace), str(tool_cache(self.host)), self.service, "install"])

    def run(self) -> dict[str, Any]:
        self.can_i_deploy()
        self.install()
        self.resolve_d1_ids()
        before = {target.label: self.serving(target) for target in self.worker.targets}
        if self.worker.d1_database:
            self.wrangler("d1", "migrations", "apply", self.worker.d1_database, "--remote")
            log(f"{self.worker.id}: D1 migrations applied to {self.worker.d1_database}")
        record = {}
        for target in self.worker.targets:
            # Created here, not up front: production appears only after the preview passed.
            old = before[target.label] or self.create(target)
            new = self.upload(target)
            log(f"{self.worker.id}: {target.label} {target.name} uploaded {new} (serving {old})")
            self.same_settings(target, old, new)
            try:
                # A deployment that failed may still have moved some traffic: it is rolled back too.
                self.move(target, new, f"autodeploy {self.commit}")
                log(f"{self.worker.id}: {target.label} {target.name} moved to {new}")
                if target.has_routes:
                    self.wrangler("triggers", "deploy", target=target)
                self.smoke(target, new)
            except Failed as failure:
                self.roll_back(target, old, new)
                raise Failed(f"{target.label} {target.name} on {new}: {failure}") from failure
            record[target.label] = {"name": target.name, "from": old, "to": new}
        return record

    def roll_back(self, target: Target, old: str, new: str) -> None:
        try:
            self.move(target, old, f"autodeploy rollback from {new}")
            log(f"{self.worker.id}: {target.label} {target.name} rolled back to {old}")
        except Failed as failure:
            log(f"{self.worker.id}: THE ROLLBACK OF {target.name} TO {old} FAILED; {new} may still serve. "
                f"Move it back by hand (wrangler versions deploy {old}@100% --name {target.name}): {failure}")


# --- one run -----------------------------------------------------------------------------------


def tool_cache(host: Host) -> pathlib.Path:
    """pnpm's store and the pnpm corepack fetched, kept across runs: the lockfile's integrity hashes
    decide what is installed; the cache only saves fetching it again."""

    return host.work / "tools"


def stage(host: Host, tree: pathlib.Path, worker: Worker) -> pathlib.Path:
    """A fresh copy of the Worker's inputs, owned by the account the container runs as."""

    cache = tool_cache(host)
    cache.mkdir(parents=True, exist_ok=True)
    command(["chown", "-R", host.workspace_owner, str(cache)])
    workspace = host.work / "work" / worker.id
    if workspace.exists():
        shutil.rmtree(workspace)
    for item in worker.inputs:
        source, target = tree / PLATFORM / item, workspace / PLATFORM / item
        target.parent.mkdir(parents=True, exist_ok=True)
        if source.is_dir():
            shutil.copytree(source, target, ignore=shutil.ignore_patterns("node_modules", ".wrangler"))
        else:
            shutil.copy2(source, target)
    command(["chown", "-R", host.workspace_owner, str(workspace)])
    return workspace


def refuse_once(host: Host, refusal: Refused) -> int:
    marker = host.state / "refused"
    message = str(refusal)
    if marker.exists() and marker.read_text(encoding="utf-8").strip() == message:
        log(f"still refused, reported before: {message}")
        return 0
    marker.write_text(message + "\n", encoding="utf-8")
    log(f"refused: {message}")
    return refusal.status


def run(host: Host) -> int:
    for switch in host.off_switches:
        if switch.exists():
            log(f"off ({switch} exists)")
            return 0
    tree = host.control_root.resolve()
    credential = credential_path(tree)
    if not credential.exists():
        log(f"off: {credential} does not exist (root ADR-0175); Workers are deployed by hand")
        return 0
    host.state.mkdir(parents=True, exist_ok=True)
    host.state.chmod(0o700)
    with open(host.state / "lock", "w", encoding="utf-8") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            log("a Worker deploy is already running")
            return 0
        # The host deploy does not wait for this run (foundation-autodeploy.sh): the two trees it reads stay
        # open here, so the release prune refuses them by name (process_references) while it runs.
        pins = [os.open(path, os.O_RDONLY) for path in (tree, (host.release_root / "current").resolve())]
        try:
            return run_locked(host, tree, credential)
        finally:
            for pin in pins:
                os.close(pin)


def run_locked(host: Host, tree: pathlib.Path, credential: pathlib.Path) -> int:
    commit = (tree / ".perfectory-control-commit").read_text(encoding="utf-8").strip()
    release = (host.release_root / "current").resolve()
    running = release.name
    if commit != running:
        log(f"the host runs {running} and the control checkout is {commit}; waiting for the host deploy")
        return 0
    try:
        workers, attempts_allowed = load_workers(tree)
        # The deployer's own files: a failure is counted against the Worker's inputs and the tool
        # that tried them, so a fix to the deployer gets fresh attempts without a hand on the host.
        tool = fingerprint(tree, list(TOOL_FILES))
        behind = []
        for worker in workers:
            digest = fingerprint(tree, worker.inputs)
            done = read_json(host.state / "workers" / f"{worker.id}.json")
            if done and done.get("fingerprint") == digest:
                continue
            failed = read_json(host.state / "failed" / f"{worker.id}.json")
            if not failed or failed.get("fingerprint") != digest or failed.get("tool") != tool:
                failed = None
            if failed and failed.get("attempts", 0) >= attempts_allowed:
                log(f"{worker.id}: gave up on these inputs after {failed['attempts']} attempts with this deployer; "
                    f"waiting for a change to either (or remove {host.state / 'failed' / (worker.id + '.json')})")
                continue
            behind.append((worker, digest, failed))
        if not behind:
            return 0
        check_credential(host, credential)
        for worker, _, _ in behind:
            if worker.smoke["kind"] == "by-pnu" and not monitor_file(tree, worker.smoke["lane"]).exists():
                # The operator writes a pack-only lane's monitor file at its cut-over (root ADR-0190):
                # until then every PNU is a 503 and the capabilities read is the whole smoke.
                if worker.born_pack_only:
                    worker.monitor = False
                    log(f"{worker.id}: the {worker.smoke['lane']} lane is not cut over "
                        f"({monitor_file(tree, worker.smoke['lane'])} does not exist); its smoke reads capabilities only")
                    continue
                raise Refused(78, f"{worker.id}: its smoke runs the {worker.smoke['lane']} serving monitor, whose file "
                                  f"{monitor_file(tree, worker.smoke['lane'])} does not exist")
    except Refused as refusal:
        return refuse_once(host, refusal)
    (host.state / "refused").unlink(missing_ok=True)

    log(f"deploying {', '.join(worker.id for worker, _, _ in behind)} from {commit}")
    failures = 0
    for worker, digest, failed in behind:
        try:
            record = Deploy(host, worker, commit, stage(host, tree, worker), release).run()
        except Failed as failure:
            failures += 1
            attempts = (failed or {}).get("attempts", 0) + 1
            write_json(host.state / "failed" / f"{worker.id}.json",
                       {"fingerprint": digest, "tool": tool, "commit": commit, "attempts": attempts,
                        "error": str(failure)[:2000]})
            log(f"{worker.id}: the deploy of {commit} failed (attempt {attempts}): {failure}")
            continue
        write_json(host.state / "workers" / f"{worker.id}.json",
                   {"fingerprint": digest, "commit": commit,
                    "deployed_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), "targets": record})
        (host.state / "failed" / f"{worker.id}.json").unlink(missing_ok=True)
        log(f"{worker.id}: deployed {commit}: " + ", ".join(f"{label} {r['from']} -> {r['to']}" for label, r in record.items()))
    return 1 if failures else 0


# --- in GitHub Actions (root ADR-0637) ----------------------------------------------------------


# A version this deployer uploaded names the commit it was made from (Deploy.upload's message): what serves is the record.
DEPLOYED_COMMIT = re.compile(r"^autodeploy ([0-9a-f]{40})\b")
# ... and, for a Worker with minted secrets, the digest of the slot versions it carries (CiDeploy.upload). A digest, not
# the version ids: a version's message holds at most 100 characters.
MINTED_MARK = re.compile(r"\bminted ([0-9a-f]{12})\b")
MINTED_ALPHABET = string.ascii_letters + string.digits


def minted_mark(versions: dict[str, str]) -> str:
    """The digest of {binding: slot version id} a version carries."""

    return hashlib.sha256("\n".join(f"{b}={v}" for b, v in sorted(versions.items())).encode()).hexdigest()[:12]
# Where the host's serving monitors copy each lane's gate sample (scripts/ops/by-pnu-serving-monitor.sh), newest by name.
GATE_SAMPLE_PREFIX = "control/by-pnu-gate-sample/"


class CiDeploy(Deploy):
    """The same deploy in cloudflare-apply.yml's workers job: the release's checkout is the workspace, the
    lockfile's Wrangler runs under pnpm with the job's CLOUDFLARE_API_TOKEN, and the edge probe reads the gate
    samples downloaded from R2 (gate_samples). The serving monitor stays on the host, hourly: a version is held to
    the capabilities read and the edge probe."""

    def __init__(self, worker: Worker, commit: str, tree: pathlib.Path):
        super().__init__(Host(), worker, commit, tree, release=tree / PLATFORM)
        self.installed = False
        self.message: str | None = None

    def pnpm(self, *args: str, check: bool = True, input: str | None = None) -> subprocess.CompletedProcess[str]:
        return command(["corepack", "pnpm", *args], check=check, cwd=self.workspace / self.service, input=input)

    def install(self) -> None:
        if not self.installed:
            self.pnpm("install", "--frozen-lockfile")
            self.pnpm("run", "config:check")
            self.installed = True

    def wrangler(self, *args: str, target: Target | None = None, check: bool = True,
                 input: str | None = None) -> subprocess.CompletedProcess[str]:
        env = ["--env", target.env] if target is not None and target.env else []
        return self.pnpm("exec", "wrangler", *args, "--config", self.config, *env, check=check, input=input)

    def probe_command(self, lane: str, target: Target) -> list[str]:
        return [sys.executable, "-I", str(self.release / "scripts/ops/by-pnu-edge-probe.py"),
                "--base-url", f"https://{target.hostname}", lane]

    def held_to_monitor(self, lane: str, target: Target) -> None:
        """The serving monitor reads the host's served documents; it stays there (root ADR-0637)."""

    def serving_message(self) -> str:
        """The message of production's serving version, read once; empty when the account lacks the Worker."""

        if self.message is None:
            production = self.worker.targets[-1]
            version = self.serving(production)
            out = "{}" if version is None else self.wrangler(
                "versions", "view", version, "--name", production.name, "--json", target=production).stdout
            try:
                self.message = (json.loads(out[out.index("{"):]).get("annotations") or {}).get("workers/message") or ""
            except ValueError as error:
                raise Failed(f"{production.name}: cannot read the message of {version}: {error}") from error
        return self.message

    def deployed_commit(self) -> str | None:
        """The commit production's serving version was uploaded from; None when the account lacks the Worker or a
        hand made that version."""

        match = DEPLOYED_COMMIT.match(self.serving_message())
        return match.group(1) if match else None

    def slot_versions(self) -> dict[str, str | None]:
        """{binding: the current version id of its slot, None while it has none}: the slot's metadata, never its
        value (no CI role may read one, the ceiling's NoWorkloadData)."""

        versions = {}
        for binding, minted in sorted(self.worker.minted.items()):
            described = json.loads(command(["aws", "secretsmanager", "describe-secret", "--region", minted.region,
                                            "--secret-id", minted.slot, "--output", "json"]).stdout)
            current = [v for v, stages in (described.get("VersionIdsToStages") or {}).items() if "AWSCURRENT" in stages]
            versions[binding] = current[0] if current else None
        return versions

    def minted_behind(self) -> bool:
        """Whether production must be given its minted secrets again: a slot has no value yet, or the serving version
        does not carry the slot versions there are (a deploy that minted and then failed, or a slot put by other
        means). False for a Worker with none."""

        if not self.worker.minted:
            return False
        versions = self.slot_versions()
        found = MINTED_MARK.search(self.serving_message())
        return None in versions.values() or found is None or found.group(1) != minted_mark(versions)

    def mint(self, target: Target, minted: Minted) -> str:
        """A new value for `minted`: set on the newest version of `target` as its secret (a version that serves nothing
        yet, which the upload after it inherits), then put in its slot, whose new version id it returns. In that order a
        failure leaves the serving version and the lanes' value as they were. The value goes only to the two commands'
        stdin, never into an argument or a log."""

        value = "".join(secrets.choice(MINTED_ALPHABET) for _ in range(minted.length))
        self.wrangler("versions", "secret", "put", minted.binding, "--name", target.name,
                      "--message", f"autodeploy {self.commit} minting {minted.binding}"[:100], target=target, input=value)
        # The value on stdin through a scalar option, read once: `--cli-input-json file://` opens its file twice and
        # a pipe is empty the second time ("Invalid JSON received", aws/aws-cli#7850).
        put = command(["aws", "secretsmanager", "put-secret-value", "--region", minted.region, "--secret-id", minted.slot,
                       "--secret-string", "file:///dev/stdin", "--output", "json"], input=value)
        log(f"{self.worker.id}: minted {minted.binding} into {minted.slot}")
        return json.loads(put.stdout)["VersionId"]

    def upload(self, target: Target, message: str | None = None) -> str:
        """Production of a Worker with minted secrets: minted first when it is behind (minted_behind), and the
        version marked with the slot versions it carries, then checked to carry each as a secret."""

        if target.label != "production" or not self.worker.minted:
            return super().upload(target, message)
        if self.minted_behind():
            versions = {binding: self.mint(target, minted) for binding, minted in sorted(self.worker.minted.items())}
        else:
            versions = self.slot_versions()
        new = super().upload(target, f"autodeploy {self.commit} minted {minted_mark(versions)}")
        carried = self.bindings(target, new)
        missing = [binding for binding in sorted(self.worker.minted) if carried.get(binding, ("",))[0] != "secret_text"]
        if missing:
            raise Failed(f"{target.name}: the uploaded version {new} lacks the minted secrets {', '.join(missing)}; "
                         f"it was not deployed")
        return new


def changed(tree: pathlib.Path, deployed: str | None, inputs: list[str]) -> bool:
    """Whether HEAD changed the Worker's inputs since `deployed` (Markdown is prose, as in fingerprint). An unknown
    commit is a change; a commit HEAD precedes is not (a newer release serves)."""

    if deployed is None:
        return True
    git = ["git", "-C", str(tree)]
    if subprocess.run([*git, "cat-file", "-e", f"{deployed}^{{commit}}"], capture_output=True, check=False).returncode:
        return True
    if subprocess.run([*git, "merge-base", "--is-ancestor", "HEAD", deployed], capture_output=True, check=False).returncode == 0:
        return False
    paths = [f"{PLATFORM}/{item}" for item in inputs]
    return subprocess.run([*git, "diff", "--quiet", deployed, "HEAD", "--", *paths, ":(exclude)*.md"],
                          capture_output=True, check=False).returncode != 0


def gate_samples(platform: pathlib.Path, directory: pathlib.Path) -> dict[str, str]:
    """Each lane's newest gate sample, {lane: file}, downloaded with the read-only credentials of the vendor's alias
    for this smoke (config/aws-platform.contract.json ci.cloudflare.vend_alias)."""

    contract = json.loads((platform / "config/aws-platform.contract.json").read_text(encoding="utf-8"))
    alias = contract["ci"]["cloudflare"]["vend_alias"]
    # Read with .get: the host unit runs this file too, and the runtime-secrets contract counts every `os.environ[...]`
    # as the unit's need. Only Actions sets the run id the vendor's audit names.
    run_id = os.environ.get("GITHUB_RUN_ID")
    if not run_id:
        raise Failed("GITHUB_RUN_ID is unset: the vendor's audit names the Actions run, so the ci mode runs in Actions only")
    answer_path = directory / "vend.json"
    command(["aws", "lambda", "invoke", "--function-name", f"{contract['tags']['project']}-r2-vend:{alias}",
             "--cli-binary-format", "raw-in-base64-out", "--payload",
             json.dumps({"call": "credentials", "lane": alias, "run_id": run_id}), str(answer_path)])
    answer = json.loads(answer_path.read_text(encoding="utf-8"))
    answer_path.unlink()
    reader = answer.get("reader")
    if not reader:
        # A refusal names codes, an inert answer the slot's name: never a value.
        raise Failed(f"the vendor's {alias} alias gave no reader: {answer.get('refused') or answer.get('inert') or sorted(answer)}")
    env = {**os.environ, "AWS_ACCESS_KEY_ID": reader["access_key_id"], "AWS_SECRET_ACCESS_KEY": reader["secret_access_key"],
           "AWS_SESSION_TOKEN": reader["session_token"], "AWS_REGION": "auto", "AWS_DEFAULT_REGION": "auto"}
    s3 = ["aws", "s3api", "--endpoint-url", f"https://{answer['account_id']}.r2.cloudflarestorage.com"]
    keys = json.loads(command([*s3, "list-objects-v2", "--bucket", answer["bucket"], "--prefix", GATE_SAMPLE_PREFIX,
                               "--query", "Contents[].Key", "--output", "json"], env=env).stdout or "null") or []
    newest: dict[str, str] = {}
    for key in keys:
        lane = key.removeprefix(GATE_SAMPLE_PREFIX).partition("/")[0]
        newest[lane] = max(newest.get(lane, ""), key)
    samples = {}
    for lane, key in sorted(newest.items()):
        samples[lane] = str(directory / f"{lane}.json")
        command([*s3, "get-object", "--bucket", answer["bucket"], "--key", key, samples[lane]], env=env)
        log(f"gate sample of {lane}: {key}")
    return samples


def run_ci(tree: pathlib.Path) -> int:
    """cloudflare-apply.yml's workers job: every listed Worker whose inputs changed since the commit its production
    version was uploaded from, from this checkout. A failed Worker fails the job and is tried again by the next
    release (the run is the record: no state, no attempt count)."""

    commit = command(["git", "-C", str(tree), "rev-parse", "HEAD"]).stdout.strip()
    try:
        workers, _ = load_workers(tree, minting=True)
    except Refused as refusal:
        log(f"refused: {refusal}")
        return refusal.status
    failures, samples = 0, None
    with tempfile.TemporaryDirectory(prefix="worker-gate-samples-") as directory:
        for worker in workers:
            deploy = CiDeploy(worker, commit, tree)
            try:
                deploy.install()
                deploy.resolve_d1_ids()  # Wrangler reads the config's D1 ids on every call
                deployed = deploy.deployed_commit()
                if deploy.minted_behind():
                    log(f"{worker.id}: production does not carry its minted secrets' slot versions; deploying it")
                elif not changed(tree, deployed, worker.inputs):
                    log(f"{worker.id}: serves {deployed}; its inputs are the same at {commit}")
                    continue
                if worker.smoke["kind"] == "by-pnu":
                    if samples is None:
                        samples = gate_samples(tree / PLATFORM, pathlib.Path(directory))
                        probe = script_module("by_pnu_edge_probe", "ops/by-pnu-edge-probe.py")
                        os.environ.update({probe.sample_variable(name): path for name, path in samples.items()})
                    lane = worker.smoke["lane"]
                    if lane not in samples:
                        # A pack-only lane is cut over by its first publish (root ADR-0190): until then its smoke is
                        # the capabilities read; any other lane without a sample has lost its monitor's copy.
                        if not worker.born_pack_only:
                            raise Failed(f"no gate sample of the {lane} lane under {GATE_SAMPLE_PREFIX}{lane}/ "
                                         f"(the host's serving monitor copies it hourly)")
                        worker.monitor = False
                        log(f"{worker.id}: the {lane} lane has no gate sample, so it is not cut over; "
                            f"its smoke reads capabilities only")
                record = deploy.run()
            except Failed as failure:
                failures += 1
                log(f"{worker.id}: the deploy of {commit} failed: {failure}")
                continue
            log(f"{worker.id}: deployed {commit}: " + ", ".join(f"{label} {r['from']} -> {r['to']}" for label, r in record.items()))
    return 1 if failures else 0


def main(argv: list[str] | None = None) -> int:
    if (sys.argv[1:] if argv is None else argv) == ["ci"]:
        return run_ci(pathlib.Path(__file__).resolve().parents[4])
    # Root ADR-0637: the Workers deploy from GitHub Actions; the host's unit, its token and its half of this file go
    # once the release that turned it off is live.
    log("off: the Workers deploy from GitHub Actions (cloudflare-apply.yml workers, root ADR-0637)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
