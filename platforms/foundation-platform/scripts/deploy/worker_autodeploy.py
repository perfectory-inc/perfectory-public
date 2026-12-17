#!/usr/bin/env python3
"""The Cloudflare Workers' deploy (root ADR-0175), from GitHub Actions (root ADR-0637).

`worker_autodeploy.py ci` is cloudflare-apply.yml's workers job (run_ci), from the release's checkout. It:

- deploys exactly the Workers config/worker-deploys.contract.json lists, and of those only the ones
  whose inputs changed since the commit production's serving version was uploaded from (Markdown is
  prose, not the Worker); a Worker whose Wrangler config names a Worker other than its gateway
  block's is refused before anything runs;
- per by-PNU Worker, before anything is uploaded: can-i-deploy (root ADR-0336) — the new version
  must read every major of a registered subject that the serving version says it reads (Deploy.can_i_deploy);
- per Worker: dependencies from the lockfile and `config:check`, D1 migrations when the entry has
  them, then for the preview Worker (when the gateway has one) and then production: upload a
  version, refuse it unless it carries every variable and secret the version serving now has
  (keep_vars inherits them from the latest upload, which need not be the one serving), move 100% to
  it, apply the config's routes, and hold it to the smoke (for a by-PNU Worker: capabilities, then
  the edge probe's GET-twice reads of every lane it serves and its media, root ADR-0327, against
  each lane's newest gate sample); a smoke that fails moves 100% back to the version that served before.
  A listed Worker the account lacks is first created by `wrangler deploy` in its turn (root ADR-0196);
- mints the secrets a Worker checks (config/aws-platform.contract.json collect.minted_source_secrets)
  when production does not carry their slots' current versions (Deploy.minted_behind).

A failed Worker fails the job and is tried again by the next release. Every version id is logged.
"""

from __future__ import annotations

import dataclasses
import hashlib
import json
import os
import pathlib
import re
import secrets
import string
import subprocess
import sys
import tempfile
import time
from typing import Any

# The shared redaction of what a subprocess printed (orchestration/redaction/redact.py, W130).
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "orchestration" / "redaction"))
from redact import redact  # noqa: E402

PLATFORM = "platforms/foundation-platform"
VERSION_ID = re.compile(r"Version ID:\s*([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})")
# Cloudflare's answer for a script the account does not have (2026-10-12, the unit-price Worker).
WORKER_ABSENT = "[code: 10007]"
VARIABLE_TYPES = ("plain_text", "json")
SECRET_TYPES = ("secret_text", "secret_key")


class Refused(Exception):
    """The tree cannot be deployed from; nothing was done. Carries the exit status."""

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
    # A by-PNU smoke runs the edge probe; off only for a pack-only lane not cut over yet.
    probe: bool = True
    # A lane of `by_pnu_lanes` born pack-only (root ADR-0190): its first publish is its cut-over, so
    # it may deploy before it has a gate sample. The parcel and building lanes are pack-only too
    # (ADR-0274) but were cut over long ago: a missing gate sample there fails the Worker.
    born_pack_only: bool = False
    # The registered subjects (root ADR-0336) the lanes this Worker serves own, with the majors this
    # tree's registry lists: what the new version reads (it bundles the same file).
    document_schemas: dict[str, list[int]] = dataclasses.field(default_factory=dict)
    # The secrets the deploy mints for this Worker, by binding (Deploy.mint).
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
    return {entry["subject"]: [entry["revision"]["major"]]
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


def load_workers(tree: pathlib.Path) -> list[Worker]:
    """The listed Workers, each checked against its gateway block and its Wrangler config, with its minted secrets."""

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
                              document_schemas=served_document_schemas(platform, gateways, entry["gateway"])
                              if entry["smoke"]["kind"] == "by-pnu" else {},
                              minted=minted_secrets(platform, entry["gateway"], block)))
    return workers


# --- commands ----------------------------------------------------------------------------------


def command(args: list[str], check: bool = True, cwd: pathlib.Path | None = None,
            env: dict[str, str] | None = None, input: str | None = None) -> subprocess.CompletedProcess[str]:
    # `input` goes to the command's stdin and never into a message: a minted value travels there (Deploy.mint).
    result = subprocess.run(args, capture_output=True, text=True, check=False, cwd=cwd, env=env, input=input)
    if check and result.returncode != 0:
        tail = (result.stdout + result.stderr).strip().splitlines()[-20:]
        raise Failed(f"{' '.join(args[:6])}... exited {result.returncode}:\n  " + "\n  ".join(tail))
    return result


# A version this deployer uploaded names the commit it was made from (Deploy.upload's message): what serves is the record.
DEPLOYED_COMMIT = re.compile(r"^autodeploy ([0-9a-f]{40})\b")
# ... and, for a Worker with minted secrets, the digest of the slot versions it carries (Deploy.upload). A digest, not
# the version ids: a version's message holds at most 100 characters.
MINTED_MARK = re.compile(r"\bminted ([0-9a-f]{12})\b")
MINTED_ALPHABET = string.ascii_letters + string.digits


def minted_mark(versions: dict[str, str]) -> str:
    """The digest of {binding: slot version id} a version carries."""

    return hashlib.sha256("\n".join(f"{b}={v}" for b, v in sorted(versions.items())).encode()).hexdigest()[:12]


# Where each lane's gate sample is kept in R2, newest by name (gate_samples).
GATE_SAMPLE_PREFIX = "control/by-pnu-gate-sample/"


class Deploy:
    """One Worker's deploy from the release's checkout: the lockfile's Wrangler runs under pnpm with the job's
    CLOUDFLARE_API_TOKEN, and the edge probe reads the gate samples downloaded from R2 (gate_samples)."""

    # How often, and how far apart, a smoke asks the hostname before it gives up.
    poll_tries = 24
    poll_seconds = 5.0

    def __init__(self, worker: Worker, commit: str, tree: pathlib.Path):
        self.worker, self.commit, self.workspace = worker, commit, tree
        self.platform = tree / PLATFORM
        self.service = f"{PLATFORM}/{worker.service_dir}"
        # The config Wrangler is given; resolve_d1_ids() swaps in a derived copy in the workspace.
        self.config = worker.wrangler_config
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

    def upload(self, target: Target) -> str:
        """A new version of `target`, its id. Production of a Worker with minted secrets: minted first when it is
        behind (minted_behind), and the version marked with the slot versions it carries, then checked to carry each
        as a secret."""

        if target.label != "production" or not self.worker.minted:
            return self.upload_version(target, f"autodeploy {self.commit}")
        if self.minted_behind():
            versions = {binding: self.mint(target, minted) for binding, minted in sorted(self.worker.minted.items())}
        else:
            versions = self.slot_versions()
        new = self.upload_version(target, f"autodeploy {self.commit} minted {minted_mark(versions)}")
        carried = self.bindings(target, new)
        missing = [binding for binding in sorted(self.worker.minted) if carried.get(binding, ("",))[0] != "secret_text"]
        if missing:
            raise Failed(f"{target.name}: the uploaded version {new} lacks the minted secrets {', '.join(missing)}; "
                         f"it was not deployed")
        return new

    def upload_version(self, target: Target, message: str) -> str:
        out = self.wrangler("versions", "upload", "--message", message, "--tag", self.commit[:12], target=target)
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
                    for why in registry.can_i_deploy(registry.load(self.platform), subject, major,
                                                     {"the new version": mine})]
        if refusals:
            raise Failed(f"can-i-deploy: {production.hostname} serves documents the new version cannot read: "
                         + "; ".join(refusals))
        log(f"{self.worker.id}: can-i-deploy: the new version reads every major {production.hostname} reads")

    def wait_for(self, url: str, accept, what: str) -> None:
        seen = None
        for attempt in range(self.poll_tries):
            status, headers = self.answer(url)
            seen = (status, headers)
            if accept(status, headers):
                return
            if attempt + 1 < self.poll_tries:
                time.sleep(self.poll_seconds)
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
            if self.worker.probe:
                self.probed(smoke["lane"], target)
        else:
            url = f"https://{target.hostname}{smoke['path']}"
            self.wait_for(url, lambda status, _: status == smoke["status"], str(smoke["status"]))
        log(f"{self.worker.id}: {target.label} {target.name} passed its smoke on {version}")

    def probed(self, lane: str, target: Target) -> None:
        """The edge probe (root ADR-0327) pointed at this hostname: every lane the Worker serves read with GET twice,
        a document each and, on the parcel edge, a blob. HEAD and a single read miss the edge copy's path: 2026-10-29
        every cached photo answered 500."""

        result = command(self.probe_command(lane, target), check=False)
        if result.returncode != 0:
            tail = (result.stdout + result.stderr).strip().splitlines()[-20:]
            raise Failed(f"the edge probe of {target.hostname} failed (exit {result.returncode}):\n  " + "\n  ".join(tail))
        log(f"{self.worker.id}: {target.label} {target.name} passed the edge probe")

    def probe_command(self, lane: str, target: Target) -> list[str]:
        return [sys.executable, "-I", str(self.platform / "scripts/ops/by-pnu-edge-probe.py"),
                "--base-url", f"https://{target.hostname}", lane]

    # -- the whole deploy --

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


# --- in GitHub Actions (root ADR-0637) ----------------------------------------------------------


def changed(tree: pathlib.Path, deployed: str | None, inputs: list[str]) -> bool:
    """Whether HEAD changed the Worker's inputs since `deployed` (Markdown is prose, not the Worker). An unknown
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
    # Only Actions sets the run id the vendor's audit names.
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
    release (the serving version is the record: no state, no attempt count)."""

    commit = command(["git", "-C", str(tree), "rev-parse", "HEAD"]).stdout.strip()
    try:
        workers = load_workers(tree)
    except Refused as refusal:
        log(f"refused: {refusal}")
        return refusal.status
    failures, samples = 0, None
    with tempfile.TemporaryDirectory(prefix="worker-gate-samples-") as directory:
        for worker in workers:
            deploy = Deploy(worker, commit, tree)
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
                        # the capabilities read; any other lane without a sample has lost it.
                        if not worker.born_pack_only:
                            raise Failed(f"no gate sample of the {lane} lane under {GATE_SAMPLE_PREFIX}{lane}/")
                        worker.probe = False
                        log(f"{worker.id}: the {lane} lane has no gate sample, so it is not cut over; "
                            f"its smoke reads capabilities only")
                record = deploy.run()
            except Failed as failure:
                failures += 1
                log(f"{worker.id}: the deploy of {commit} failed: {failure}")
                continue
            log(f"{worker.id}: deployed {commit}: " + ", ".join(f"{label} {r['from']} -> {r['to']}" for label, r in record.items()))
    return 1 if failures else 0


def run_probe(tree: pathlib.Path) -> int:
    """edge-probe.yml: every by-PNU Worker read on its production hostname with GET twice against its lane's newest
    gate sample (root ADR-0327), between deploys as the host's quarter-hourly timer did until 2026-12-17. A lane that
    fails is one `edge-probe` annotation naming the lane and the hostname, never a PNU; ci_alert.py tells Slack when
    that set changes. A lane without a gate sample is not cut over and is skipped; a run that probed none fails."""

    try:
        workers = [worker for worker in load_workers(tree) if worker.smoke["kind"] == "by-pnu"]
    except Refused as refusal:
        log(f"refused: {refusal}")
        return refusal.status
    failed, probed = [], 0
    with tempfile.TemporaryDirectory(prefix="edge-probe-samples-") as directory:
        samples = gate_samples(tree / PLATFORM, pathlib.Path(directory))
        probe = script_module("by_pnu_edge_probe", "ops/by-pnu-edge-probe.py")
        env = {**os.environ, **{probe.sample_variable(name): path for name, path in samples.items()}}
        for worker in workers:
            lane = worker.smoke["lane"]
            target = next(target for target in worker.targets if target.label == "production")
            if lane not in samples:
                log(f"{worker.id}: the {lane} lane has no gate sample, so it is not cut over; not probed")
                continue
            probed += 1
            result = command([sys.executable, "-I", str(tree / PLATFORM / "scripts/ops/by-pnu-edge-probe.py"),
                              "--base-url", f"https://{target.hostname}", lane], check=False, env=env)
            print(redact(result.stdout + result.stderr).strip(), flush=True)
            if result.returncode != 0:
                failed.append(f"{lane} on {target.hostname}")
    for finding in failed:
        print(f"::error title=edge-probe::{finding} failed the edge probe", flush=True)
    if not probed:
        print("::error title=edge-probe-count::no by-PNU lane has a gate sample: nothing shows the edges serve", flush=True)
        return 1
    log(f"probed {probed} lane(s), {len(failed)} failed")
    return 1 if failed else 0


def main(argv: list[str] | None = None) -> int:
    mode = sys.argv[1:] if argv is None else argv
    tree = pathlib.Path(__file__).resolve().parents[4]
    if mode == ["ci"]:
        return run_ci(tree)
    if mode == ["probe"]:
        return run_probe(tree)
    print("usage: worker_autodeploy.py ci|probe", file=sys.stderr)
    return 64


if __name__ == "__main__":
    sys.exit(main())
