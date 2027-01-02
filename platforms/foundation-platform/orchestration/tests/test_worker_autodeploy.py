"""The Cloudflare Workers' deploy from GitHub Actions (scripts/deploy/worker_autodeploy.py ci).

A fixture checkout holds the real contracts and Wrangler configs and a stub source per gateway, in a git history of its
own. Stand-ins answer for the rest: `corepack` plays pnpm and Wrangler against a small fake account, `curl` answers
each hostname with the version serving it, `aws` plays the R2 vendor, R2 and the minted secrets' slots, and the
checkout's edge probe logs what it was asked.
"""

import contextlib
import importlib.util
import io
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
ROOT = PLATFORM.parents[1]
SCRIPT = PLATFORM / "scripts/deploy/worker_autodeploy.py"
CONTRACT = json.loads((PLATFORM / "config/worker-deploys.contract.json").read_text(encoding="utf-8"))
GATEWAYS = json.loads((PLATFORM / "config/r2-connections.contract.json").read_text(encoding="utf-8"))
# A gateway behind the Seoul front door is deployed and read on its origin hostname.
ORIGINS = {door["gateway"]: door["origin_hostname"] for door in json.loads(
    (PLATFORM / "config/cdn-front-door.contract.json").read_text(encoding="utf-8"))["doors"].values() if "gateway" in door}


def block(gateway):
    """A top-level gateway block, or a dotted path into one (`by_pnu_lanes.<lane>`)."""
    found = GATEWAYS
    for part in gateway.split("."):
        found = found[part]
    return found


def production_hostname(gateway):
    return ORIGINS.get(gateway) or block(gateway)["public_hostname"]


UNLISTED = "someone-elses-script"
TILE_SOURCE = "admin-11111111-1111-4111-8111-111111111111"
PROOF_TILE = GATEWAYS["vector_tile_gateway"]["proof_tile"]


def manifest(base):
    return {"publication_units": {"admin": {"source": {"tiles_url_template": f"{base}/{TILE_SOURCE}/{{z}}/{{x}}/{{y}}"}}}}
OLD = "00000000-0000-4000-8000-{:012d}"
MAP_EDITS = GATEWAYS["map_edit_gateway"]["d1_database_name"]
D1_ID = "11111111-2222-4333-8444-555555555555"
D1_ACCOUNT = [{"uuid": D1_ID, "name": MAP_EDITS}, {"uuid": "66666666-7777-4888-9999-000000000000", "name": "other"}]

spec = importlib.util.spec_from_file_location("worker_autodeploy", SCRIPT)
autodeploy = importlib.util.module_from_spec(spec)
sys.modules["worker_autodeploy"] = autodeploy
spec.loader.exec_module(autodeploy)

# pnpm in the gateway's directory: install and config:check are logged; `exec wrangler` plays Wrangler against a
# small fake account (cloud.json: each Worker's versions, their bindings, the one at 100%), which also holds a script no
# contract lists. Every call is logged with the Worker it acted on.
FAKE_COREPACK = r'''#!/usr/bin/env python3
import json, os, pathlib, sys, uuid
args = sys.argv[1:]
root = pathlib.Path(os.environ["FIXTURE_ROOT"])
cloud_path = root / "cloud.json"
here = pathlib.Path.cwd()
def log(entry):
    with open(root / "calls.log", "a") as out:
        out.write(json.dumps(entry) + "\n")
assert args[0] == "pnpm", args
if args[1] in ("install", "run"):
    log({"action": " ".join(args[1:]), "dir": here.name})
    sys.exit(0)
assert args[1:3] == ["exec", "wrangler"], args
cloud = json.loads(cloud_path.read_text())
w = args[3:]
def option(name):
    return w[w.index(name) + 1] if name in w else None
assert os.environ.get("CLOUDFLARE_API_TOKEN") and os.environ.get("CLOUDFLARE_ACCOUNT_ID"), \
    "wrangler ran without the job's token and account id"
config = json.loads((here / option("--config")).read_text())
env = option("--env")
section = config["env"][env] if env else config
name = option("--name") or section["name"]
assert name == section["name"], f"--name {name} is not the config's {section['name']}"
action = "deploy" if w[0] == "deploy" else " ".join(w[:2])
log({"action": action, "name": name, "args": w})
fail = os.environ.get("FIXTURE_FAIL", "")
if f"{action}:{name}" in fail.split(","):
    sys.exit(1)
if name not in cloud and action != "deploy":
    # Wrangler 4.86.0 on a script the account does not have (2026-10-12).
    print(f"A request to the Cloudflare API (/workers/scripts/{name}/deployments) failed.\n"
          "  This Worker does not exist on your account. [code: 10007]", file=sys.stderr)
    sys.exit(1)
worker = cloud.setdefault(name, {"versions": {}})
if action in ("deploy", "versions upload"):
    # Without it Wrangler 4.86.0 reads each newly bound bucket, and the deploy's token may not (2026-12-28).
    assert "--no-experimental-provision" in args, "Wrangler would make the storage the config names"
# Wrangler 4.86.0 on a D1 binding without an id (2026-10-10).
databases = json.loads(os.environ.get("FIXTURE_D1", "[]"))
if action != "d1 list" and any(not d.get("database_id") for d in config.get("d1_databases") or []):
    print("Found a database with name or binding but it is missing a database_id", file=sys.stderr)
    sys.exit(1)
for d in (config.get("d1_databases") or []) if action != "d1 list" else []:
    assert d["database_id"] in [x["uuid"] for x in databases], "a database_id the account does not have"
if action == "d1 list":
    print(json.dumps(databases))
elif action == "deployments status":
    if name in os.environ.get("FIXTURE_SPLIT", "").split():
        print(json.dumps({"versions": [{"version_id": worker["serving"], "percentage": 90},
                                       {"version_id": worker["latest"], "percentage": 10}]}))
    else:
        print(json.dumps({"versions": [{"version_id": worker["serving"], "percentage": 100}]}))
elif action == "versions view" and worker.setdefault("unknown", {}).get(w[2], 0) > 0:
    # Cloudflare on a version uploaded a second ago (2026-12-28).
    worker["unknown"][w[2]] -= 1
    cloud_path.write_text(json.dumps(cloud))
    print("The requested Worker version could not be found, please check the ID being passed and try again. [code: 100146]",
          file=sys.stderr)
    sys.exit(1)
elif action == "versions view":
    # Wrangler 4.86.0 prints the API's version: the upload's message is annotations["workers/message"].
    print(json.dumps({"id": w[2], "annotations": {"workers/message": worker.get("messages", {}).get(w[2])},
                      "resources": {"bindings": worker["versions"][w[2]]}}))
elif action == "versions upload":
    # The latest upload's secrets, then the config's own variables.
    bindings = [b for b in worker["versions"][worker["latest"]]
                if b["name"] not in os.environ.get("FIXTURE_DROP", "").split()
                and b["type"] not in ("plain_text", "json")]
    for key, value in (section.get("vars") or {}).items():
        bindings = [b for b in bindings if b["name"] != key] + [{"type": "plain_text", "name": key, "text": value}]
    version = str(uuid.uuid4())
    worker["versions"][version] = bindings
    worker.setdefault("unknown", {})[version] = int(os.environ.get("FIXTURE_UNKNOWN", "0"))
    worker["latest"] = version
    worker.setdefault("messages", {})[version] = option("--message")
    print(f"Uploaded {name}\nWorker Version ID: {version}")
elif action == "versions secret":
    # Wrangler 4.86.0's `versions secret put KEY`: the latest version again with the secret, read from stdin, serving
    # nothing. The fixture keeps the value beside the version so a test can compare it with the slot's.
    value = sys.stdin.read()
    assert value and value not in " ".join(args), "the value went into an argument"
    version = str(uuid.uuid4())
    worker["versions"][version] = [b for b in worker["versions"][worker["latest"]] if b["name"] != w[3]] + [
        {"type": "secret_text", "name": w[3]}]
    worker.setdefault("secret_values", {})[w[3]] = value
    worker["latest"] = version
    worker.setdefault("messages", {})[version] = option("--message")
    print(f"Created version {version} with secret {w[3]}.")
elif action == "versions deploy":
    version = w[2].removesuffix("@100%")
    assert version in worker["versions"], version
    worker["serving"] = version
elif action == "deploy":
    # Creates the script (and its custom domains) at a version of the config's variables alone.
    version = str(uuid.uuid4())
    worker["versions"][version] = [{"type": "plain_text", "name": k, "text": v}
                                   for k, v in (section.get("vars") or {}).items()]
    worker["serving"] = worker["latest"] = version
    worker.setdefault("messages", {})[version] = option("--message")
    print(f"Deployed {name}\nCurrent Version ID: {version}")
cloud_path.write_text(json.dumps(cloud))
'''

# Each URL answers with the version serving its hostname; FIXTURE_BROKEN hostnames answer 500 from
# any version uploaded in the test.
FAKE_CURL = r'''#!/usr/bin/env python3
import json, os, pathlib, sys
root = pathlib.Path(os.environ["FIXTURE_ROOT"])
url = sys.argv[-1]
host, _, path = url.removeprefix("https://").partition("/")
with open(root / "curl.log", "a") as out:
    out.write(url + "\n")
cloud = json.loads((root / "cloud.json").read_text())
hosts = json.loads((root / "hosts.json").read_text())
serving = cloud[hosts[host]["worker"]]["serving"]
if "-D" not in sys.argv:
    # A body read: the document the fixture gives the path.
    print(json.dumps(hosts[host].get("bodies", {}).get("/" + path, {})))
    sys.exit(0)
status = hosts[host]["paths"].get("/" + path, 404)
if host in os.environ.get("FIXTURE_BROKEN", "").split() and not serving.startswith("00000000-"):
    status = 500
print(f"HTTP/2 {status}\nfoundation-worker-version: {serving}\n")
'''
# The vendor's alias answers a reader; R2 lists FIXTURE_GATE_SAMPLES and serves each key as a sample naming its key.
FAKE_AWS = r'''#!/usr/bin/env python3
import json, os, pathlib, sys
args = sys.argv[1:]
root = pathlib.Path(os.environ["FIXTURE_ROOT"])
# The slots' calls (Deploy.mint) apart: aws.log holds the vendor's and R2's, which the by-PNU tests read.
with open(root / ("secrets.log" if args[:1] == ["secretsmanager"] else "aws.log"), "a") as out:
    out.write(json.dumps({"args": args, "key": os.environ.get("AWS_ACCESS_KEY_ID")}) + "\n")
if args[:2] == ["lambda", "invoke"]:
    pathlib.Path(args[-1]).write_text(json.dumps({"account_id": "acc", "bucket": "lakehouse", "writer": None, "reader": {
        "access_key_id": "reader-key", "secret_access_key": "s", "session_token": "t"}}))
elif "list-objects-v2" in args:
    print(json.dumps(json.loads(os.environ["FIXTURE_GATE_SAMPLES"]) or None))
elif "get-object" in args:
    pathlib.Path(args[-1]).write_text(json.dumps({"sample": [args[args.index("--key") + 1]]}))
elif args[:2] == ["secretsmanager", "describe-secret"]:
    # The slot's metadata: its current version id, never its value (slots.json: {slot: {"current", "value"}}).
    slots = json.loads((root / "slots.json").read_text()) if (root / "slots.json").exists() else {}
    slot = slots.get(args[args.index("--secret-id") + 1])
    print(json.dumps({"VersionIdsToStages": {slot["current"]: ["AWSCURRENT"]} if slot else {}}))
elif args[:2] == ["secretsmanager", "put-secret-value"]:
    # The value comes on stdin through --secret-string, read once; --cli-input-json reads its file twice, so a
    # pipe would be empty the second time (aws/aws-cli#7850).
    assert "--cli-input-json" not in args and args[args.index("--secret-string") + 1] == "file:///dev/stdin", args
    request = {"SecretId": args[args.index("--secret-id") + 1], "SecretString": sys.stdin.read()}
    slots = json.loads((root / "slots.json").read_text()) if (root / "slots.json").exists() else {}
    import uuid
    slots[request["SecretId"]] = {"current": str(uuid.uuid4()), "value": request["SecretString"]}
    (root / "slots.json").write_text(json.dumps(slots))
    print(json.dumps({"VersionId": slots[request["SecretId"]]["current"]}))
elif args[:1] == ["secretsmanager"]:
    sys.exit(f"no CI role reads a workload secret: {args[:2]}")
'''
# The edge probe of the checkout: logs its hostname and the samples it was given; FIXTURE_PROBE_FAILS hostnames fail.
FAKE_PROBE = r'''import json, os, pathlib, sys
root = pathlib.Path(os.environ["FIXTURE_ROOT"])
host = sys.argv[sys.argv.index("--base-url") + 1].removeprefix("https://")
samples = {k: json.loads(pathlib.Path(v).read_text())["sample"] for k, v in os.environ.items()
           if k.endswith("_BY_PNU_SERVING_MONITOR_SAMPLE_PATH")}
with open(root / "probe.log", "a") as out:
    out.write(json.dumps({"host": host, "lane": sys.argv[-1], "samples": samples}) + "\n")
sys.exit(1 if host in os.environ.get("FIXTURE_PROBE_FAILS", "").split() else 0)
'''
GATE = "control/by-pnu-gate-sample/"
SAMPLES = [f"{GATE}parcel/20261201T000000Z-aaaaaaaaaaaa.json", f"{GATE}parcel/20261202T000000Z-bbbbbbbbbbbb.json",
           f"{GATE}building/20261202T000000Z-cccccccccccc.json"]


@unittest.skipUnless(os.name == "posix", "the stand-ins are executables on PATH")
class TheWorkersDeployFromCi(unittest.TestCase):
    """cloudflare-apply.yml's workers job: `worker_autodeploy.py ci` from the release's checkout."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="worker-autodeploy-")
        self.addCleanup(temp.cleanup)
        root = self.root = pathlib.Path(temp.name)
        tree = self.tree = root / "tree"
        platform = tree / "platforms/foundation-platform"
        (platform / "config").mkdir(parents=True)
        for name in ("worker-deploys.contract.json", "r2-connections.contract.json", "cdn-front-door.contract.json",
                     "load-test.contract.json", "aws-platform.contract.json", "personal-data.contract.json"):
            shutil.copy(PLATFORM / "config" / name, platform / "config" / name)
        shutil.copytree(PLATFORM / "contracts/schema-registry", platform / "contracts/schema-registry")
        # The Workers' shared code and their one lockfile, inputs of each.
        shutil.copytree(PLATFORM / "services/edge-worker", platform / "services/edge-worker",
                        ignore=shutil.ignore_patterns("node_modules"))
        for name in ("package.json", "pnpm-lock.yaml", "pnpm-workspace.yaml"):
            shutil.copy(PLATFORM / "services" / name, platform / "services" / name)
        (platform / "scripts/ops").mkdir(parents=True)
        (platform / "scripts/ops/by-pnu-edge-probe.py").write_text(FAKE_PROBE)
        for entry in CONTRACT["workers"]:
            service = platform / entry["service_dir"]
            (service / "src").mkdir(parents=True, exist_ok=True)
            shutil.copy(PLATFORM / entry["service_dir"] / entry["wrangler_config"], service / entry["wrangler_config"])
            (service / "src/index.ts").write_text(f"// {entry['id']}\n")

        # The fake account: every listed Worker (and its preview) at one version with a CORS value
        # set in the dashboard, and a script no contract lists.
        cloud, hosts, self.names = {}, {}, {}
        for number, entry in enumerate(CONTRACT["workers"]):
            gateway = block(entry["gateway"])
            names = [(gateway["worker_name"], ORIGINS.get(entry["gateway"]) or gateway.get("public_hostname")
                      or entry["smoke"]["hostname"])]
            if entry.get("preview"):
                preview = gateway["section_packs"]["preview_worker"]
                names.insert(0, (preview["worker_name"], preview["public_hostname"]))
            self.names[entry["id"]] = [name for name, _ in names]
            for index, (name, hostname) in enumerate(names):
                version = OLD.format(number * 10 + index)
                cloud[name] = {"serving": version, "latest": version, "versions": {version: [
                    {"type": "plain_text", "name": "FOUNDATION_PLATFORM_CORS_ALLOWED_ORIGINS", "text": "https://app.example.test"},
                    {"type": "plain_text", "name": "A_HAND_SETTING", "text": "set in the dashboard"},
                    {"type": "secret_text", "name": "A_SECRET"},
                    {"type": "r2_bucket", "name": "BUCKET", "bucket_name": "b"}]}}
                if entry["smoke"]["kind"] == "by-pnu":
                    paths = {gateway["request_path"]["capabilities"]: 200}
                else:
                    paths = {entry["smoke"]["path"]: entry["smoke"]["status"]}
                hosts[hostname] = {"worker": name, "paths": paths}
                if entry["smoke"].get("manifest_units"):
                    # The served manifest names one unit under the public base; its proof tile answers 200 here.
                    prefix = gateway["request_path"]["prefix"]
                    hosts[hostname]["bodies"] = {gateway["runtime_manifest"]["path"]: manifest(
                        f"https://{gateway['public_hostname']}{prefix}")}
                    paths[f"{prefix}/{TILE_SOURCE}/{PROOF_TILE}"] = 200
                    paths[gateway["runtime_manifest"]["path"]] = 200
        cloud[UNLISTED] = {"serving": OLD.format(999), "latest": OLD.format(999), "versions": {OLD.format(999): []}}
        (root / "cloud.json").write_text(json.dumps(cloud))
        (root / "hosts.json").write_text(json.dumps(hosts))
        self.bin = root / "bin"
        self.bin.mkdir()
        for name, body in (("corepack", FAKE_COREPACK), ("curl", FAKE_CURL), ("aws", FAKE_AWS)):
            (self.bin / name).write_text(body)
            (self.bin / name).chmod(0o755)
        poll = mock.patch.multiple(autodeploy.Deploy, poll_tries=2, poll_seconds=0)
        poll.start()
        self.addCleanup(poll.stop)
        self.git("init", "-q", "-b", "main")
        self.commit()

    def calls(self):
        path = self.root / "calls.log"
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

    def cloud(self):
        return json.loads((self.root / "cloud.json").read_text())

    def acted_on(self, action):
        return [call["name"] for call in self.calls() if call["action"] == action]

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.tree), "-c", "user.name=t", "-c", "user.email=t@example.test", *args],
                              check=True, capture_output=True, text=True).stdout.strip()

    def commit(self):
        self.git("add", "-A", "--", ".", ":(exclude,glob)**/autodeploy.*")  # the run's derived D1 config is not the tree's
        self.git("commit", "-q", "--allow-empty", "-m", "change")
        return self.git("rev-parse", "HEAD")

    def ci(self, run=None, **env):
        saved = dict(os.environ)
        os.environ.update({"PATH": f"{self.bin}:{saved['PATH']}", "FIXTURE_ROOT": str(self.root),
                           "CLOUDFLARE_API_TOKEN": "x", "CLOUDFLARE_ACCOUNT_ID": "y", "GITHUB_RUN_ID": "7", "FIXTURE_D1": json.dumps(D1_ACCOUNT),
                           "FIXTURE_GATE_SAMPLES": json.dumps(SAMPLES), **env})
        self.output = io.StringIO()
        try:
            with contextlib.redirect_stdout(self.output):
                return (run or autodeploy.run_ci)(self.tree)
        finally:
            os.environ.clear()
            os.environ.update(saved)

    def probes(self):
        path = self.root / "probe.log"
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

    # -- the deploy of one Worker --

    def test_the_preview_goes_first_and_production_only_after_its_smoke(self):
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        preview, production = self.names["parcel-gateway"]
        steps = [(c["action"], c["name"]) for c in self.calls() if c.get("name") in (preview, production)]
        order = [step for step in steps if step[0] in ("versions upload", "versions deploy")]
        self.assertEqual(order, [("versions upload", preview), ("versions deploy", preview),
                                 ("versions upload", production), ("versions deploy", production)])
        probed = [entry["host"] for entry in self.probes() if entry["lane"] == "parcel"]
        self.assertEqual(probed, [block("parcel_by_pnu_gateway")["section_packs"]["preview_worker"]["public_hostname"],
                                  production_hostname("parcel_by_pnu_gateway")])

    def test_a_front_door_gateway_is_read_on_its_origin_hostname_never_on_its_public_one(self):
        # A switched public name is CloudFront, which answers from its cache and drops
        # the version pin, so a smoke there would judge a copy instead of the version just deployed.
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        reads = (self.root / "curl.log").read_text()
        probed = {entry["host"] for entry in self.probes()}
        for gateway, origin in ORIGINS.items():
            self.assertIn(f"https://{origin}", reads)
            self.assertNotIn(f"https://{block(gateway)['public_hostname']}", reads)
            self.assertNotIn(block(gateway)["public_hostname"], probed)

    def test_a_document_major_moved_in_a_generated_registry_deploys_every_worker_that_bundles_it(self):
        # 2026-12-18: the registry is generated and not tracked, so its change was in no diff and no Worker was deployed.
        registry = "platforms/foundation-platform/contracts/schema-registry/registry.json"
        generator = self.tree / "scripts/catalog/declared_definitions.py"
        generator.parent.mkdir(parents=True)
        # `show --root R --rev REV --path P`: the stand-in's definition is one tracked file it prints.
        generator.write_text("import subprocess, sys\na = sys.argv\nsys.stdout.write(subprocess.run(['git', '-C', a[3], 'show', "
                             "a[5] + ':definition.json'], capture_output=True, text=True, check=True).stdout)\n")
        definition = self.tree / "definition.json"
        definition.write_text((self.tree / registry).read_text())
        self.git("rm", "-q", "--cached", registry)
        (self.tree / ".gitignore").write_text(f"/{registry}\n")
        self.commit()
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        (self.root / "calls.log").unlink()
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        self.assertEqual(self.acted_on("versions upload"), [], "the same registry deploys nothing")
        moved = definition.read_text().replace('"major": 1', '"major": 9', 1)
        definition.write_text(moved)
        (self.tree / registry).write_text(moved)
        self.commit()
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        self.assertEqual(set(self.acted_on("versions upload")),
                         {name for worker in ("parcel-gateway", "building-gateway", "unit-price-gateway")
                          for name in self.names[worker]})

    def without(self, worker_id):
        cloud = self.cloud()
        for name in self.names[worker_id]:
            del cloud[name]
        (self.root / "cloud.json").write_text(json.dumps(cloud))

    def test_a_listed_worker_the_account_lacks_is_created_after_its_preview_passed(self):
        # 2026-10-12: the unit-price Worker, new in its release, failed three times on code 10007.
        preview, production = self.names["unit-price-gateway"]
        self.without("unit-price-gateway")
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        steps = [(c["action"], c["name"]) for c in self.calls() if c.get("name") in (preview, production)
                 and c["action"] in ("deploy", "versions upload", "versions deploy")]
        self.assertEqual(steps, [("deploy", preview), ("versions upload", preview), ("versions deploy", preview),
                                 ("deploy", production), ("versions upload", production),
                                 ("versions deploy", production)])
        self.assertIn(f"production {production} did not exist; created at", self.output.getvalue())
        # Only the absent one is created.
        self.assertEqual(set(self.acted_on("deploy")), {preview, production})

    def test_a_new_worker_whose_preview_fails_is_never_created_in_production(self):
        preview, production = self.names["unit-price-gateway"]
        self.without("unit-price-gateway")
        hostname = block("by_pnu_lanes.unit-price")["section_packs"]["preview_worker"]["public_hostname"]
        self.assertEqual(self.ci(FIXTURE_BROKEN=hostname), 1)
        self.assertIn(preview, self.cloud())
        self.assertNotIn(production, self.cloud())
        self.assertNotIn(production, self.acted_on("versions upload"))

    def test_map_edit_applies_its_d1_migrations_before_it_uploads(self):
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        actions = [c["action"] for c in self.calls() if c.get("name") == "foundation-map-edit-gateway"]
        self.assertLess(actions.index("d1 migrations"), actions.index("versions upload"))

    def test_the_d1_id_is_looked_up_by_name_into_a_derived_config_only(self):
        # 2026-10-10, the first production run: the repository's config has no database_id.
        entry = next(e for e in CONTRACT["workers"] if e["id"] == "map-edit-gateway")
        service = self.tree / "platforms/foundation-platform" / entry["service_dir"]
        repo, derived = service / entry["wrangler_config"], service / f"autodeploy.{entry['wrangler_config']}"
        repo_before = repo.read_bytes()
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        self.assertEqual(repo.read_bytes(), repo_before, "the config config:check read was changed")
        self.assertEqual([d["database_id"] for d in json.loads(derived.read_text())["d1_databases"]], [D1_ID])
        configs = {c["args"][c["args"].index("--config") + 1] for c in self.calls()
                   if c.get("name") == "foundation-map-edit-gateway" and c["action"] != "d1 list"}
        self.assertEqual(configs, {derived.name})
        self.assertNotIn(D1_ID, self.output.getvalue())

    def test_a_d1_database_the_account_lacks_or_holds_twice_is_refused_by_name(self):
        for account in ([D1_ACCOUNT[1]], [D1_ACCOUNT[0], {**D1_ACCOUNT[0], "uuid": D1_ACCOUNT[1]["uuid"]}]):
            with self.subTest(len(account)):
                (self.root / "calls.log").unlink(missing_ok=True)
                self.assertEqual(self.ci(FIXTURE_D1=json.dumps(account)), 1)
                actions = [c["action"] for c in self.calls() if c.get("name") == "foundation-map-edit-gateway"]
                self.assertNotIn("d1 migrations", actions)
                self.assertNotIn("versions upload", actions)
                self.assertIn(f"D1 database {MAP_EDITS!r}", self.output.getvalue())
                self.assertFalse(self.cloud()["foundation-tile-gateway"]["serving"].startswith("00000000-"))

    # -- what a failure does --

    def test_a_production_smoke_that_fails_rolls_production_back(self):
        hostname = production_hostname("vector_tile_gateway")
        self.assertEqual(self.ci(FIXTURE_BROKEN=hostname), 1)
        cloud = self.cloud()
        self.assertTrue(cloud["foundation-tile-gateway"]["serving"].startswith("00000000-"), "not rolled back")
        deploys = [c["args"][2] for c in self.calls()
                   if c["action"] == "versions deploy" and c["name"] == "foundation-tile-gateway"]
        self.assertEqual(len(deploys), 2)
        self.assertTrue(deploys[1].startswith("00000000-"), "the second move is not back to the old version")
        # The others were deployed all the same.
        self.assertIn(self.names["profile-gateway"][-1], self.acted_on("versions deploy"))

    def test_a_manifest_naming_an_address_the_new_version_drops_stops_the_deploy_before_any_upload(self):
        # 2026-12-22: the gateway moved, every path answered, and the manifest still named the deleted hostname.
        hostname = production_hostname("vector_tile_gateway")
        hosts = json.loads((self.root / "hosts.json").read_text())
        path = GATEWAYS["vector_tile_gateway"]["runtime_manifest"]["path"]
        hosts[hostname]["bodies"][path] = manifest("https://tiles.example.test")
        (self.root / "hosts.json").write_text(json.dumps(hosts))
        self.assertEqual(self.ci(), 1)
        self.assertNotIn("foundation-tile-gateway", self.acted_on("versions upload"))
        self.assertIn("can-i-deploy: unit admin names its tiles at https://tiles.example.test", self.output.getvalue())

    def test_a_unit_whose_proof_tile_does_not_answer_rolls_the_tile_gateway_back(self):
        hostname = production_hostname("vector_tile_gateway")
        hosts = json.loads((self.root / "hosts.json").read_text())
        del hosts[hostname]["paths"][f"{GATEWAYS['vector_tile_gateway']['request_path']['prefix']}/{TILE_SOURCE}/{PROOF_TILE}"]
        (self.root / "hosts.json").write_text(json.dumps(hosts))
        self.assertEqual(self.ci(), 1)
        self.assertTrue(self.cloud()["foundation-tile-gateway"]["serving"].startswith("00000000-"), "not rolled back")
        self.assertIn(f"/{TILE_SOURCE}/{PROOF_TILE} never answered 200", self.output.getvalue())

    def test_a_version_that_lost_a_secret_is_never_deployed(self):
        self.assertEqual(self.ci(FIXTURE_DROP="A_SECRET"), 1)
        self.assertEqual(self.acted_on("versions deploy"), [], "a version without its secret served")
        for names in self.names.values():
            self.assertTrue(self.cloud()[names[0]]["serving"].startswith("00000000-"))

    def test_a_version_not_known_yet_is_asked_for_again_a_set_number_of_times(self):
        self.assertEqual(self.ci(FIXTURE_UNKNOWN="1"), 0, self.output.getvalue())

    def test_a_version_never_known_is_never_deployed(self):
        self.assertEqual(self.ci(FIXTURE_UNKNOWN="99"), 1)
        self.assertEqual(self.acted_on("versions deploy"), [])

    def test_a_split_deployment_is_left_to_its_canary(self):
        preview, production = self.names["parcel-gateway"]
        self.assertEqual(self.ci(FIXTURE_SPLIT=production), 1)
        self.assertNotIn(production, self.acted_on("versions upload"))
        self.assertNotIn(preview, self.acted_on("versions upload"))

    def test_a_config_that_names_another_worker_is_refused_before_anything_runs(self):
        entry = next(e for e in CONTRACT["workers"] if e["id"] == "tile-gateway")
        path = self.tree / "platforms/foundation-platform" / entry["service_dir"] / entry["wrangler_config"]
        config = json.loads(path.read_text())
        config["name"] = UNLISTED
        path.write_text(json.dumps(config))
        self.assertEqual(self.ci(), 65)
        self.assertEqual(self.calls(), [])
        self.assertEqual(self.cloud()[UNLISTED]["serving"], OLD.format(999))

    # -- the change decision, the gate samples and the minted secrets --

    def test_the_first_run_deploys_every_listed_worker_naming_the_commit_on_its_version(self):
        head = self.git("rev-parse", "HEAD")
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        listed = {name for names in self.names.values() for name in names}
        self.assertEqual(set(self.acted_on("versions deploy")), listed)
        cloud = self.cloud()
        # The Workers a slot is minted for (collect.minted_source_secrets: the map-edit gateway's tokens, and the
        # load-test tokens of the tile and by-PNU Workers, W139b) carry the slot versions on their message; a slot
        # another tree mints (minted_by) is not this deploy's.
        aws = json.loads((PLATFORM / "config/aws-platform.contract.json").read_text(encoding="utf-8"))
        minting = {autodeploy._pointer(GATEWAYS, entry["gateway"])["worker_name"]
                   for entry in aws["collect"]["minted_source_secrets"].values() if "minted_by" not in entry}
        for name in listed - minting:
            self.assertEqual(cloud[name]["messages"][cloud[name]["serving"]], f"autodeploy {head}", name)
        for name in minting:
            self.assertRegex(cloud[name]["messages"][cloud[name]["serving"]], rf"^autodeploy {head} minted [0-9a-f]{{12}}$", name)
        self.assertEqual(cloud[UNLISTED]["serving"], OLD.format(999))
        self.assertIn({"action": "install --frozen-lockfile", "dir": "foundation-tile-gateway"}, self.calls())

    def test_only_a_worker_whose_inputs_changed_since_its_serving_commit_is_deployed(self):
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        (self.root / "calls.log").unlink()
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        self.assertEqual(self.acted_on("versions upload"), [])
        (self.tree / "platforms/foundation-platform/services/foundation-tile-gateway/README.md").write_text("prose\n")
        self.commit()
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        self.assertEqual(self.acted_on("versions upload"), [], "Markdown is prose, not the Worker")
        index = self.tree / "platforms/foundation-platform/services/foundation-tile-gateway/src/index.ts"
        index.write_text(index.read_text() + "// changed\n")
        self.commit()
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        self.assertEqual(self.acted_on("versions deploy"), ["foundation-tile-gateway"])

    def test_a_commit_this_history_lacks_or_a_newer_one_decides_as_it_should(self):
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        cloud = self.cloud()
        name = "foundation-tile-gateway"
        cloud[name]["messages"][cloud[name]["serving"]] = "autodeploy " + "f" * 40
        (self.root / "cloud.json").write_text(json.dumps(cloud))
        (self.root / "calls.log").unlink()
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        self.assertEqual(self.acted_on("versions deploy"), [name], "an unknown commit is deployed over")
        # A release older than the one serving never deploys over it.
        older = self.git("rev-parse", "HEAD")
        index = self.tree / "platforms/foundation-platform/services/foundation-tile-gateway/src/index.ts"
        index.write_text(index.read_text() + "// newer\n")
        newer = self.commit()
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        self.git("checkout", "-q", older)
        (self.root / "calls.log").unlink()
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        self.assertEqual(self.acted_on("versions upload"), [], f"{older} precedes the serving {newer}")

    def test_the_probe_reads_each_lane_s_newest_gate_sample_through_the_read_only_alias(self):
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        parcel = production_hostname("parcel_by_pnu_gateway")
        probed = {entry["host"]: entry for entry in self.probes()}
        hosts = json.loads((self.root / "hosts.json").read_text())
        self.assertEqual(set(probed), {host for host, served in hosts.items()
                                       if served["worker"] in self.names["parcel-gateway"] + self.names["building-gateway"]
                                       + self.names["unit-price-gateway"]},
                         "unit-price has no sample, and its manifest is asked for all the same")
        self.assertEqual(probed[parcel]["samples"], {
            "FOUNDATION_PLATFORM_PARCEL_BY_PNU_SERVING_MONITOR_SAMPLE_PATH": [SAMPLES[1]],
            "FOUNDATION_PLATFORM_BUILDING_BY_PNU_SERVING_MONITOR_SAMPLE_PATH": [SAMPLES[2]]})
        calls = [json.loads(line) for line in (self.root / "aws.log").read_text().splitlines()]
        invoke = calls[0]["args"]
        self.assertEqual(invoke[invoke.index("--function-name") + 1], "perfectory-platform-r2-vend:by-pnu-smoke")
        self.assertEqual(json.loads(invoke[invoke.index("--payload") + 1]),
                         {"call": "credentials", "lane": "by-pnu-smoke", "run_id": "7"})
        self.assertEqual({call["key"] for call in calls[1:]}, {"reader-key"}, "R2 is read with the vended reader only")

    def test_outside_actions_the_by_pnu_workers_fail_before_the_vendor_is_called(self):
        self.assertEqual(self.ci(GITHUB_RUN_ID=""), 1)
        self.assertFalse((self.root / "aws.log").exists(), "no run id, no vendor call")
        self.assertFalse(set(self.acted_on("versions deploy")) & set(self.names["parcel-gateway"]))
        self.assertIn("GITHUB_RUN_ID is unset", self.output.getvalue())

    def test_a_cut_over_lane_without_a_gate_sample_fails_its_worker_and_the_others_deploy(self):
        self.assertEqual(self.ci(FIXTURE_GATE_SAMPLES=json.dumps(SAMPLES[2:])), 1)
        deployed = set(self.acted_on("versions deploy"))
        self.assertFalse(deployed & set(self.names["parcel-gateway"]))
        self.assertIn("foundation-tile-gateway", deployed)
        self.assertIn(f"no gate sample of the parcel lane under {GATE}parcel/", self.output.getvalue())

    def test_a_probe_that_fails_rolls_the_preview_back_and_fails_the_job(self):
        self.assertEqual(self.ci(FIXTURE_PROBE_FAILS="catalog-preview.perfectory.io"), 1)
        preview, production = self.names["parcel-gateway"]
        cloud = self.cloud()
        self.assertTrue(cloud[preview]["serving"].startswith("00000000-"), "the preview is rolled back")
        self.assertTrue(cloud[production]["serving"].startswith("00000000-"), "production is never reached")

    def test_the_map_edit_gateway_gets_the_lanes_minted_token_and_a_later_slot_version_again(self):
        gateway = GATEWAYS["map_edit_gateway"]
        name = gateway["worker_name"]
        aws = json.loads((PLATFORM / "config/aws-platform.contract.json").read_text(encoding="utf-8"))
        # Every slot minted for this gateway (the tile lanes', the ledger lane's and the observer's tokens), by binding.
        minted = {gateway[entry["binding"]]: (f"{aws['tags']['project']}/source/{aws['collect']['source_secrets'][slot]}",
                                             entry["length"])
                  for slot, entry in aws["collect"]["minted_source_secrets"].items() if entry["gateway"] == "map_edit_gateway"}
        self.assertIn(gateway["lane_write_token_binding"], minted)
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        slots, cloud = json.loads((self.root / "slots.json").read_text()), self.cloud()
        serving = cloud[name]["serving"]
        for binding, (slot, length) in minted.items():
            with self.subTest(binding=binding):
                self.assertEqual(len(slots[slot]["value"]), length)
                self.assertEqual(cloud[name]["secret_values"][binding], slots[slot]["value"],
                                 "the Worker checks what the lanes present")
                self.assertIn({"type": "secret_text", "name": binding}, cloud[name]["versions"][serving])
        self.assertTrue(cloud[name]["messages"][serving].endswith(
            "minted " + autodeploy.minted_mark({binding: slots[slot]["current"] for binding, (slot, _) in minted.items()})))
        logs = "".join((self.root / log).read_text() for log in ("calls.log", "aws.log", "secrets.log")
                       if (self.root / log).exists()) + self.output.getvalue()
        for slot, _ in minted.values():
            self.assertNotIn(slots[slot]["value"], logs, "the value is never in an argument or a log")
        # Nothing changed: nothing is minted or uploaded.
        (self.root / "calls.log").unlink()
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        self.assertEqual(self.acted_on("versions upload"), [])
        # A slot version the serving version does not carry (a deploy that minted, then failed): every one minted again.
        binding = gateway["lane_write_token_binding"]
        slot = minted[binding][0]
        value = slots[slot]["value"]
        slots[slot]["current"] = "99999999-9999-4999-8999-999999999999"
        (self.root / "slots.json").write_text(json.dumps(slots))
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        self.assertEqual(self.acted_on("versions secret"), [name] * len(minted))
        self.assertEqual(self.acted_on("versions deploy"), [name])
        renewed = json.loads((self.root / "slots.json").read_text())[slot]
        self.assertEqual(self.cloud()[name]["secret_values"][binding], renewed["value"])
        self.assertNotEqual(renewed["value"], value)

    def test_an_upload_without_the_minted_secret_is_not_deployed(self):
        name = GATEWAYS["map_edit_gateway"]["worker_name"]
        self.assertEqual(self.ci(FIXTURE_DROP=GATEWAYS["map_edit_gateway"]["lane_write_token_binding"]), 1)
        self.assertNotIn(name, self.acted_on("versions deploy"))
        self.assertIn("lacks the minted secrets", self.output.getvalue())

    def test_only_the_ci_mode_runs(self):
        # The edge probe runs on AWS (infra/aws/edge-probe.tf), not here.
        for argv in ([], ["run"], ["probe"]):
            with self.subTest(argv=argv), contextlib.redirect_stderr(io.StringIO()) as error:
                self.assertEqual(autodeploy.main(argv), 64)
                self.assertIn("usage: worker_autodeploy.py ci", error.getvalue())
        self.assertEqual(self.calls(), [])


class TheContract(unittest.TestCase):
    def test_every_wrangler_config_in_the_platform_is_listed(self):
        listed = {(e["service_dir"], e["wrangler_config"]) for e in CONTRACT["workers"]}
        found = {(path.parent.relative_to(PLATFORM).as_posix(), path.name)
                 for path in (PLATFORM / "services").glob("*/wrangler*.jsonc")}
        self.assertEqual(found, listed, "a Worker never deployed, or an entry with no config")

    def test_a_workers_inputs_hold_every_file_its_code_reads_outside_its_directory(self):
        # Asked of the code: every relative import or URL that leaves the service directory.
        reference = re.compile(r"""(?:from\s+|new URL\(\s*|import\(\s*)["'](\.\.?/[^"']+)["']""")
        for entry in CONTRACT["workers"]:
            service = PLATFORM / entry["service_dir"]
            inputs = [PLATFORM / item for item in entry["inputs"]]
            for path in [*service.glob("src/**/*.ts"), *service.glob("scripts/*.mjs")]:
                for target in reference.findall(path.read_text(encoding="utf-8")):
                    resolved = (path.parent / target).resolve()
                    with self.subTest(entry=entry["id"], file=path.name, target=target):
                        self.assertTrue(any(resolved == item or item in resolved.parents for item in inputs),
                                        f"{target} is not under {entry['inputs']}")


class AWorkerConfig(unittest.TestCase):
    def test_keep_vars_is_refused(self):
        with self.assertRaises(autodeploy.Refused):
            autodeploy._target("production", None, {"keep_vars": True, "vars": {}}, "w", "w.example.test")
        self.assertEqual(autodeploy._target("production", None, {"vars": {"A": "b"}}, "w", "w.example.test").name, "w")


if __name__ == "__main__":
    unittest.main()
