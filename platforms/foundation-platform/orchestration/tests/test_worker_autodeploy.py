"""The data host deploys the Cloudflare Workers by itself (scripts/deploy/worker_autodeploy.py, root
ADR-0175).

A fixture host holds a control checkout (the real contracts and Wrangler configs, a stub source per
gateway), the release it runs, and the token's and monitors' files where the fixture's copy of the
runtime-secrets contract says. Stand-ins answer for the rest: `docker` plays Wrangler against a small
fake account (cloud.json: each Worker's versions, their bindings, the one at 100%), which also holds
a script no contract lists; `curl` answers each hostname with the version serving it; `systemctl`
and `systemd-run` play the serving monitor. scripts/deploy/worker-wrangler.sh runs for real.
"""

import contextlib
import functools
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

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
ROOT = PLATFORM.parents[1]
SCRIPT = PLATFORM / "scripts/deploy/worker_autodeploy.py"
CONTRACT = json.loads((PLATFORM / "config/worker-deploys.contract.json").read_text(encoding="utf-8"))
GATEWAYS = json.loads((PLATFORM / "config/r2-connections.contract.json").read_text(encoding="utf-8"))
# A gateway behind the Seoul front door is deployed and read on its origin hostname (root ADR-0461).
ORIGINS = {door["gateway"]: door["origin_hostname"] for door in json.loads(
    (PLATFORM / "config/cdn-front-door.contract.json").read_text(encoding="utf-8"))["doors"].values() if "gateway" in door}


def block(gateway):
    """A top-level gateway block, or a dotted path into one (`by_pnu_lanes.<lane>`, root ADR-0190)."""
    found = GATEWAYS
    for part in gateway.split("."):
        found = found[part]
    return found


def production_hostname(gateway):
    return ORIGINS.get(gateway) or block(gateway)["public_hostname"]
COMMIT = "a" * 40
UNLISTED = "someone-elses-script"
OLD = "00000000-0000-4000-8000-{:012d}"
MAP_EDITS = GATEWAYS["map_edit_gateway"]["d1_database_name"]
D1_ID = "11111111-2222-4333-8444-555555555555"
D1_ACCOUNT = [{"uuid": D1_ID, "name": MAP_EDITS}, {"uuid": "66666666-7777-4888-9999-000000000000", "name": "other"}]

spec = importlib.util.spec_from_file_location("worker_autodeploy", SCRIPT)
autodeploy = importlib.util.module_from_spec(spec)
sys.modules["worker_autodeploy"] = autodeploy
spec.loader.exec_module(autodeploy)

# Wrangler, against cloud.json. Every call is logged with the Worker it acted on.
FAKE_DOCKER = r'''#!/usr/bin/env python3
import json, os, pathlib, sys, uuid
args = sys.argv[1:]
root = pathlib.Path(os.environ["FIXTURE_ROOT"])
cloud_path = root / "cloud.json"
cloud = json.loads(cloud_path.read_text())
mount = args[args.index("-v") + 1].split(":")[0]
workdir = pathlib.Path(mount) / args[args.index("-w") + 1].removeprefix("/work/")
def log(entry):
    with open(root / "calls.log", "a") as out:
        out.write(json.dumps(entry) + "\n")
if "install" in " ".join(args[-1:]):
    log({"action": "install", "dir": workdir.name})
    sys.exit(0)
w = args[args.index("wrangler") + 1:]
def option(name):
    return w[w.index(name) + 1] if name in w else None
assert "CLOUDFLARE_API_TOKEN" in args and "CLOUDFLARE_ACCOUNT_ID" in args, "wrangler ran without the credential names"
assert os.environ.get("CLOUDFLARE_API_TOKEN") == os.environ["FOUNDATION_PLATFORM_WORKERS_WRITER_TOKEN"], \
    "wrangler did not get the Workers token under the one name it reads"
config = json.loads((workdir / option("--config")).read_text())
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
elif action == "versions view":
    # Wrangler 4.86.0 prints the API's version: the upload's message is annotations["workers/message"].
    print(json.dumps({"id": w[2], "annotations": {"workers/message": worker.get("messages", {}).get(w[2])},
                      "resources": {"bindings": worker["versions"][w[2]]}}))
elif action == "versions upload":
    # keep_vars: the variables of the latest upload, then the config's own.
    bindings = [b for b in worker["versions"][worker["latest"]]
                if b["name"] not in os.environ.get("FIXTURE_DROP", "").split()]
    for key, value in (section.get("vars") or {}).items():
        bindings = [b for b in bindings if b["name"] != key] + [{"type": "plain_text", "name": key, "text": value}]
    version = str(uuid.uuid4())
    worker["versions"][version] = bindings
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
    # A body read: the capabilities answer the fixture gives the host (can-i-deploy).
    print(json.dumps(hosts[host].get("capabilities", {})))
    sys.exit(0)
status = hosts[host]["paths"].get("/" + path, 404)
if host in os.environ.get("FIXTURE_BROKEN", "").split() and not serving.startswith("00000000-"):
    status = 500
print(f"HTTP/2 {status}\nfoundation-worker-version: {serving}\n")
'''

FAKE_SYSTEMCTL = r'''#!/usr/bin/env bash
printf '%s\n' "$*" >> "${FIXTURE_ROOT}/systemctl.log"
if [[ "$1" == show && "$*" == *EnvironmentFiles* && "${!#}" == foundation-by-pnu-edge-probe.service ]]; then
  printf '%s (ignore_errors=yes)\n' "${FIXTURE_ROOT}/parcel-serving-monitor.env"
elif [[ "$1" == show && "$*" == *EnvironmentFiles* ]]; then
  printf '%s (ignore_errors=no)\n%s (ignore_errors=yes)\n' "${FIXTURE_ROOT}/recovery.env" "${FIXTURE_ROOT}/monitor-${!#}.env"
fi
'''

# The monitor writes its report where it is told and exits non-zero on a breach. FIXTURE_MONITOR_FAILS
# makes a 500 (a content failure), FIXTURE_MONITOR_CRASH a run that stops before its report, and
# FIXTURE_P95 ({hostname: [p95 of its 1st read, its 2nd, ...]}) the latency; 300 ms otherwise.
FAKE_SYSTEMD_RUN = r'''#!/usr/bin/env python3
import json, os, pathlib, sys
args = sys.argv[1:]
root = pathlib.Path(os.environ["FIXTURE_ROOT"])
line = " ".join(args)
moved = root / "opt/releases" / ("b" * 40)
if os.environ.get("FIXTURE_MOVE_CURRENT") and not moved.exists():
    # The host deploy switches `current` while this run is under way.
    moved.mkdir(parents=True)
    (root / "opt/current").unlink()
    (root / "opt/current").symlink_to(pathlib.Path("releases") / ("b" * 40))
if "by-pnu-edge-probe.py" in line:
    # The edge probe (root ADR-0327): FIXTURE_PROBE_FAILS hostnames answer a cache hit with 500.
    host = args[args.index("--base-url") + 1].removeprefix("https://")
    with open(root / "probe.log", "a") as out:
        out.write(line + "\n")
    with open(root / "smoke.log", "a") as out:
        out.write(f"probe {host}\n")
    sys.exit(1 if host in os.environ.get("FIXTURE_PROBE_FAILS", "").split() else 0)
with open(root / "monitor.log", "a") as out:
    out.write(line + "\n")
env = dict(args[i + 1].split("=", 1) for i, arg in enumerate(args) if arg == "-E")
host = next(v for k, v in env.items() if k.endswith("_MONITOR_BASE_URL")).removeprefix("https://")
with open(root / "smoke.log", "a") as out:
    out.write(f"monitor {host}\n")
if host in os.environ.get("FIXTURE_MONITOR_CRASH", "").split():
    sys.exit(1)
counts = root / "monitor-reads.json"
seen = json.loads(counts.read_text()) if counts.exists() else {}
plan = json.loads(os.environ.get("FIXTURE_P95", "{}")).get(host, [])
p95 = plan[seen.get(host, 0)] if seen.get(host, 0) < len(plan) else 300.0
seen[host] = seen.get(host, 0) + 1
counts.write_text(json.dumps(seen))
broken = os.environ.get("FIXTURE_MONITOR_FAILS", "no such host") in line
report = {"pnus": 20, "answered": 20, "failures": ["a sample PNU: http_500"] if broken else [],
          "drifted_from_served": [], "latency_ms": {"p50": p95 / 2, "p95": p95},
          "latency_p95_max_ms": 3000.0}
report["passed"] = not broken and p95 <= 3000.0
path = next((v for k, v in env.items() if k.endswith("_MONITOR_REPORT_PATH")), None)
if path:
    pathlib.Path(path).write_text(json.dumps(report))
sys.exit(0 if report["passed"] else 1)
'''


class TheHostDeploysTheWorkers(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="worker-autodeploy-")
        self.addCleanup(temp.cleanup)
        root = self.root = pathlib.Path(temp.name)
        tree = self.tree = root / "control" / "releases" / COMMIT
        platform = tree / "platforms/foundation-platform"
        (platform / "config").mkdir(parents=True)
        for name in ("worker-deploys.contract.json", "r2-connections.contract.json", "cdn-front-door.contract.json",
                     "load-test.contract.json"):
            shutil.copy(PLATFORM / "config" / name, platform / "config" / name)
        shutil.copytree(PLATFORM / "contracts/schema-registry", platform / "contracts/schema-registry")
        # The tile and by-PNU Workers' shared visitor code (W139b), an input of each.
        shutil.copytree(PLATFORM / "services/edge-visitor", platform / "services/edge-visitor")
        (platform / "scripts/deploy").mkdir(parents=True)
        for name in autodeploy.TOOL_FILES:
            if (PLATFORM / name).is_dir():
                shutil.copytree(PLATFORM / name, platform / name)
            else:
                (platform / name).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy(PLATFORM / name, platform / name)
        # The token's and the monitors' files live where the fixture's runtime-secrets contract says.
        secrets = json.loads((PLATFORM / "config/runtime-secrets.contract.json").read_text(encoding="utf-8"))
        self.credential = root / "cloudflare-deploy.env"
        for group in secrets["groups"]:
            if group["name"] == "cloudflare-deploy":
                group["path"] = str(self.credential)
            elif group["name"].endswith("-serving-monitor"):
                group["path"] = str(root / f"{group['name']}.env")
                pathlib.Path(group["path"]).write_text("X=1\n")
        (platform / "config/runtime-secrets.contract.json").write_text(json.dumps(secrets))
        for entry in CONTRACT["workers"]:
            service = platform / entry["service_dir"]
            (service / "src").mkdir(parents=True, exist_ok=True)
            shutil.copy(PLATFORM / entry["service_dir"] / entry["wrangler_config"], service / entry["wrangler_config"])
            (service / "src/index.ts").write_text(f"// {entry['id']}\n")
        (tree / ".perfectory-control-commit").write_text(COMMIT + "\n")
        (root / "control/current").symlink_to(pathlib.Path("releases") / COMMIT)
        (root / "opt/releases" / COMMIT).mkdir(parents=True)
        (root / "opt/current").symlink_to(pathlib.Path("releases") / COMMIT)
        self.credential.write_text("FOUNDATION_PLATFORM_WORKERS_WRITER_TOKEN=x\nCLOUDFLARE_ACCOUNT_ID=y\n")
        self.credential.chmod(0o600)

        # The fake account: every listed Worker (and its preview) at one version with a CORS value
        # set in the dashboard, and a script no contract lists.
        cloud, hosts, self.names = {}, {}, {}
        for number, entry in enumerate(CONTRACT["workers"]):
            # A gateway is a top-level block or a dotted path into one (`by_pnu_lanes.<lane>`).
            block = functools.reduce(lambda value, key: value[key], entry["gateway"].split("."), GATEWAYS)
            names = [(block["worker_name"], ORIGINS.get(entry["gateway"]) or block.get("public_hostname")
                      or entry["smoke"]["hostname"])]
            if entry.get("preview"):
                preview = block["section_packs"]["preview_worker"]
                names.insert(0, (preview["worker_name"], preview["public_hostname"]))
            self.names[entry["id"]] = [name for name, _ in names]
            for index, (name, hostname) in enumerate(names):
                version = OLD.format(number * 10 + index)
                cloud[name] = {"serving": version, "latest": version, "versions": {version: [
                    {"type": "plain_text", "name": "FOUNDATION_PLATFORM_CORS_ALLOWED_ORIGINS", "text": "https://app.example.test"},
                    {"type": "secret_text", "name": "A_SECRET"},
                    {"type": "r2_bucket", "name": "BUCKET", "bucket_name": "b"}]}}
                if entry["smoke"]["kind"] == "by-pnu":
                    paths = {block["request_path"]["capabilities"]: 200}
                else:
                    paths = {entry["smoke"]["path"]: entry["smoke"]["status"]}
                hosts[hostname] = {"worker": name, "paths": paths}
        cloud[UNLISTED] = {"serving": OLD.format(999), "latest": OLD.format(999), "versions": {OLD.format(999): []}}
        (root / "cloud.json").write_text(json.dumps(cloud))
        (root / "hosts.json").write_text(json.dumps(hosts))
        self.bin = root / "bin"
        self.bin.mkdir()
        for name, body in (("docker", FAKE_DOCKER), ("curl", FAKE_CURL), ("systemctl", FAKE_SYSTEMCTL),
                           ("systemd-run", FAKE_SYSTEMD_RUN), ("chown", "#!/bin/sh\nexit 0\n")):
            (self.bin / name).write_text(body)
            (self.bin / name).chmod(0o755)
        self.host = autodeploy.Host(
            control_root=root / "control/current", release_root=root / "opt", state=root / "state", work=root / "cache",
            off_switches=(root / "autodeploy.off", root / "worker-autodeploy.off"),
            credential_uid=os.getuid(), workspace_owner="0:0", poll_tries=2, poll_seconds=0)

    def tick(self, **env):
        saved = dict(os.environ)
        os.environ.update({"PATH": f"{self.bin}:{saved['PATH']}", "FIXTURE_ROOT": str(self.root),
                           "FOUNDATION_PLATFORM_WORKERS_WRITER_TOKEN": "x", "CLOUDFLARE_ACCOUNT_ID": "y",
                           "FIXTURE_D1": json.dumps(D1_ACCOUNT), **env})
        self.output = io.StringIO()
        try:
            with contextlib.redirect_stdout(self.output):
                return autodeploy.run(self.host)
        finally:
            os.environ.clear()
            os.environ.update(saved)

    def calls(self):
        path = self.root / "calls.log"
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

    def cloud(self):
        return json.loads((self.root / "cloud.json").read_text())

    def acted_on(self, action):
        return [call["name"] for call in self.calls() if call["action"] == action]

    def change(self, worker_id):
        entry = next(e for e in CONTRACT["workers"] if e["id"] == worker_id)
        path = self.tree / "platforms/foundation-platform" / entry["service_dir"] / "src/index.ts"
        path.write_text(path.read_text() + "// changed\n")

    # -- what is deployed --

    def test_the_first_run_deploys_every_listed_worker_and_nothing_else(self):
        self.assertEqual(self.tick(), 0)
        listed = {name for names in self.names.values() for name in names}
        self.assertEqual(set(self.acted_on("versions deploy")), listed)
        self.assertNotIn(UNLISTED, {call["name"] for call in self.calls() if "name" in call})
        cloud = self.cloud()
        self.assertEqual(cloud[UNLISTED]["serving"], OLD.format(999))
        for name in listed:
            self.assertFalse(cloud[name]["serving"].startswith("00000000-"), f"{name} was not deployed")
        record = json.loads((self.host.state / "workers/parcel-gateway.json").read_text())
        self.assertEqual(record["commit"], COMMIT)
        self.assertEqual(set(record["targets"]), {"preview", "production"})
        self.assertEqual(record["targets"]["production"]["to"], cloud["foundation-parcel-gateway"]["serving"])

    def test_nothing_changed_nothing_runs(self):
        self.assertEqual(self.tick(), 0)
        before = len(self.calls())
        self.assertEqual(self.tick(), 0)
        self.assertEqual(len(self.calls()), before)

    def test_only_the_worker_whose_sources_changed_is_deployed(self):
        self.assertEqual(self.tick(), 0)
        (self.root / "calls.log").unlink()
        self.change("tile-gateway")
        self.assertEqual(self.tick(), 0)
        self.assertEqual(self.acted_on("versions deploy"), ["foundation-tile-gateway"])

    def test_a_readme_edit_deploys_nothing(self):
        self.assertEqual(self.tick(), 0)
        entry = next(e for e in CONTRACT["workers"] if e["id"] == "tile-gateway")
        (self.tree / "platforms/foundation-platform" / entry["service_dir"] / "README.md").write_text("prose\n")
        before = len(self.calls())
        self.assertEqual(self.tick(), 0)
        self.assertEqual(len(self.calls()), before)

    def test_a_shared_input_deploys_every_worker_built_from_it(self):
        self.assertEqual(self.tick(), 0)
        (self.root / "calls.log").unlink()
        self.change("parcel-gateway")  # one source, every by-PNU lane (root ADR-0160, ADR-0190)
        self.assertEqual(self.tick(), 0)
        shared = [entry["id"] for entry in CONTRACT["workers"]
                  if entry["service_dir"] == "services/foundation-by-pnu-gateway"]
        self.assertGreaterEqual(len(shared), 3)
        self.assertEqual(sorted(self.acted_on("versions deploy")),
                         sorted(name for worker in shared for name in self.names[worker]))

    def test_the_preview_goes_first_and_production_only_after_its_smoke(self):
        self.assertEqual(self.tick(), 0)
        preview, production = self.names["parcel-gateway"]
        steps = [(c["action"], c["name"]) for c in self.calls() if c.get("name") in (preview, production)]
        order = [step for step in steps if step[0] in ("versions upload", "versions deploy")]
        self.assertEqual(order, [("versions upload", preview), ("versions deploy", preview),
                                 ("versions upload", production), ("versions deploy", production)])
        monitors = (self.root / "monitor.log").read_text().splitlines()
        parcel = [line for line in monitors if line.endswith(" parcel")]
        self.assertEqual(len(parcel), 2)
        self.assertIn("MONITOR_BASE_URL=https://catalog-preview.perfectory.io", parcel[0])
        self.assertIn(f"MONITOR_BASE_URL=https://{production_hostname('parcel_by_pnu_gateway')}", parcel[1])

    def test_a_front_door_gateway_is_read_on_its_origin_hostname_never_on_its_public_one(self):
        # Root ADR-0461: a switched public name is CloudFront, which answers from its cache and drops
        # the version pin, so a smoke there would judge a copy instead of the version just deployed.
        self.assertEqual(self.tick(), 0)
        reads = "\n".join((self.root / name).read_text() for name in ("curl.log", "monitor.log", "probe.log"))
        for gateway, origin in ORIGINS.items():
            self.assertIn(f"https://{origin}", reads)
            self.assertNotIn(f"https://{block(gateway)['public_hostname']}", reads)

    def set_capabilities(self, hostname, answer):
        hosts = json.loads((self.root / "hosts.json").read_text())
        hosts[hostname]["capabilities"] = answer
        (self.root / "hosts.json").write_text(json.dumps(hosts))

    def test_can_i_deploy_passes_a_version_that_reads_every_major_the_serving_one_reads(self):
        # Root ADR-0336: the parcel Worker serves the public auction subject; its serving version
        # names the majors it reads, and the new one (this tree's registry) reads the same.
        subject = "foundation-platform.parcel_public_auction_by_pnu"
        production = production_hostname("parcel_by_pnu_gateway")
        self.set_capabilities(production, {"document_schemas": {subject: [1]}})
        self.assertEqual(self.tick(), 0)
        self.assertIn("parcel-gateway: can-i-deploy: the new version reads every major", self.output.getvalue())

    def test_can_i_deploy_does_not_compare_a_serving_version_built_before_the_registry(self):
        self.assertEqual(self.tick(), 0)
        self.assertIn(f"parcel-gateway: {production_hostname('parcel_by_pnu_gateway')} names no document schemas it reads",
                      self.output.getvalue())

    def test_can_i_deploy_refuses_a_version_that_drops_a_major_still_served_before_any_upload(self):
        # 2026-10-29: a reader built against one version list was put in front of documents of
        # another (the web preview refused the public auction's v2). Here the serving version reads a
        # major this tree's registry does not list: the new version could not read what is served.
        subject = "foundation-platform.parcel_public_auction_by_pnu"
        production = production_hostname("parcel_by_pnu_gateway")
        self.set_capabilities(production, {"document_schemas": {subject: [1, 7]}})
        self.assertEqual(self.tick(), 1)
        preview, live = self.names["parcel-gateway"]
        self.assertNotIn(preview, self.acted_on("versions upload"))
        self.assertNotIn(live, self.acted_on("versions upload"))
        failed = json.loads((self.host.state / "failed/parcel-gateway.json").read_text())
        self.assertIn("can-i-deploy", failed["error"])
        self.assertIn("not 7", failed["error"])
        # The other Workers deployed all the same.
        self.assertTrue((self.host.state / "workers/building-gateway.json").exists())

    def test_a_pack_only_lane_is_held_to_its_monitor_once_it_is_cut_over(self):
        # Before the cut-over the operator has written no monitor file: the smoke is capabilities only.
        monitor_env = self.root / "unit-price-serving-monitor.env"
        monitor_env.unlink()
        self.assertEqual(self.tick(), 0)
        self.assertIn("unit-price-gateway: the unit-price lane is not cut over", self.output.getvalue())
        lines = (self.root / "monitor.log").read_text().splitlines()
        self.assertEqual([line for line in lines if line.endswith(" unit-price")], [])
        # The cut-over's monitor-sample step writes it: from then on every deploy runs the monitor.
        monitor_env.write_text("X=1\n")
        self.change("unit-price-gateway")
        self.assertEqual(self.tick(), 0)
        lines = [line for line in (self.root / "monitor.log").read_text().splitlines() if line.endswith(" unit-price")]
        preview = GATEWAYS["by_pnu_lanes"]["unit-price"]["section_packs"]["preview_worker"]["public_hostname"]
        self.assertEqual(len(lines), 2)
        self.assertIn(f"FOUNDATION_PLATFORM_UNIT_PRICE_BY_PNU_SERVING_MONITOR_BASE_URL=https://{preview}", lines[0])
        # A breach rolls the lane back like any other.
        self.change("unit-price-gateway")
        self.assertEqual(self.tick(FIXTURE_MONITOR_FAILS="unit-price"), 1)

    def test_each_by_pnu_hostname_is_probed_with_get_before_its_monitor(self):
        # Root ADR-0327: 2026-10-29 every cached photo answered 500 while a HEAD check passed.
        self.assertEqual(self.tick(), 0)
        parcel = production_hostname("parcel_by_pnu_gateway")
        smoke = (self.root / "smoke.log").read_text().splitlines()
        for host in ("catalog-preview.perfectory.io", parcel):
            self.assertLess(smoke.index(f"probe {host}"), smoke.index(f"monitor {host}"))
        probes = (self.root / "probe.log").read_text().splitlines()
        line = next(line for line in probes if f"--base-url https://{parcel} " in line)
        self.assertTrue(line.endswith(" parcel"), line)
        self.assertIn("User=foundation-platform", line)
        self.assertNotIn("recovery.env", line, "the probe needs no secret")

    def test_a_probe_that_fails_rolls_the_preview_back_and_never_reaches_production(self):
        preview, production = self.names["parcel-gateway"]
        self.assertEqual(self.tick(FIXTURE_PROBE_FAILS="catalog-preview.perfectory.io"), 1)
        self.assertNotIn(production, self.acted_on("versions upload"))
        self.assertTrue(self.cloud()[preview]["serving"].startswith("00000000-"), "the preview was not rolled back")
        failed = json.loads((self.host.state / "failed/parcel-gateway.json").read_text())
        self.assertIn("the edge probe of catalog-preview.perfectory.io failed", failed["error"])

    def test_a_production_probe_that_fails_rolls_production_back(self):
        parcel = production_hostname("parcel_by_pnu_gateway")
        self.assertEqual(self.tick(FIXTURE_PROBE_FAILS=parcel), 1)
        self.assertTrue(self.cloud()["foundation-parcel-gateway"]["serving"].startswith("00000000-"), "not rolled back")

    def without(self, worker_id):
        cloud = self.cloud()
        for name in self.names[worker_id]:
            del cloud[name]
        (self.root / "cloud.json").write_text(json.dumps(cloud))

    def test_a_listed_worker_the_account_lacks_is_created_after_its_preview_passed(self):
        # 2026-10-12: the unit-price Worker, new in its release, failed three times on code 10007.
        preview, production = self.names["unit-price-gateway"]
        self.without("unit-price-gateway")
        self.assertEqual(self.tick(), 0)
        steps = [(c["action"], c["name"]) for c in self.calls() if c.get("name") in (preview, production)
                 and c["action"] in ("deploy", "versions upload", "versions deploy")]
        self.assertEqual(steps, [("deploy", preview), ("versions upload", preview), ("versions deploy", preview),
                                 ("deploy", production), ("versions upload", production),
                                 ("versions deploy", production)])
        record = json.loads((self.host.state / "workers/unit-price-gateway.json").read_text())
        self.assertEqual(record["targets"]["production"]["to"], self.cloud()[production]["serving"])
        self.assertIn(f"production {production} did not exist; created at", self.output.getvalue())
        # Only the absent one is created.
        self.assertEqual(set(self.acted_on("deploy")), {preview, production})

    def test_a_new_worker_whose_preview_fails_is_never_created_in_production(self):
        preview, production = self.names["unit-price-gateway"]
        self.without("unit-price-gateway")
        hostname = GATEWAYS["by_pnu_lanes"]["unit-price"]["section_packs"]["preview_worker"]["public_hostname"]
        self.assertEqual(self.tick(FIXTURE_BROKEN=hostname), 1)
        self.assertIn(preview, self.cloud())
        self.assertNotIn(production, self.cloud())
        self.assertNotIn(production, self.acted_on("versions upload"))

    def test_workspaces_and_the_package_cache_live_off_the_state_disk_and_the_cache_is_kept(self):
        # 2026-11-19: six Workers took 82 min on /data, each install fetching everything again.
        self.assertEqual(self.tick(), 0)
        self.assertFalse((self.host.state / "work").exists(), "a workspace was staged on the state disk")
        self.assertTrue((self.host.work / "work/parcel-gateway").is_dir())
        cache = self.host.work / "tools"
        (cache / "pnpm-store").mkdir(parents=True, exist_ok=True)
        (cache / "pnpm-store/kept").write_text("x")
        self.assertEqual(self.tick(), 0)
        self.assertTrue((cache / "pnpm-store/kept").exists(), "the next run threw the package cache away")

    def test_map_edit_applies_its_d1_migrations_before_it_uploads(self):
        self.assertEqual(self.tick(), 0)
        actions = [c["action"] for c in self.calls() if c.get("name") == "foundation-map-edit-gateway"]
        self.assertLess(actions.index("d1 migrations"), actions.index("versions upload"))

    def map_edit_configs(self):
        entry = next(e for e in CONTRACT["workers"] if e["id"] == "map-edit-gateway")
        relative = pathlib.Path("platforms/foundation-platform") / entry["service_dir"]
        workspace = self.host.work / "work/map-edit-gateway" / relative
        return (self.tree / relative / entry["wrangler_config"], workspace / entry["wrangler_config"],
                workspace / f"autodeploy.{entry['wrangler_config']}")

    def test_the_d1_id_is_looked_up_by_name_into_the_work_copy_only(self):
        # 2026-10-10, the first production run: the repository's config has no database_id.
        repo, rendered, derived = self.map_edit_configs()
        repo_before = repo.read_bytes()
        self.assertEqual(self.tick(), 0)
        self.assertEqual(repo.read_bytes(), repo_before)
        self.assertNotIn("database_id", rendered.read_text(), "the copy config:check read was changed")
        self.assertEqual([d["database_id"] for d in json.loads(derived.read_text())["d1_databases"]], [D1_ID])
        configs = {c["args"][c["args"].index("--config") + 1] for c in self.calls()
                   if c.get("name") == "foundation-map-edit-gateway" and c["action"] != "d1 list"}
        self.assertEqual(configs, {derived.name})
        self.assertNotIn(D1_ID, self.output.getvalue())

    def test_a_d1_database_the_account_lacks_or_holds_twice_is_refused_by_name(self):
        for account in ([D1_ACCOUNT[1]], [D1_ACCOUNT[0], {**D1_ACCOUNT[0], "uuid": D1_ACCOUNT[1]["uuid"]}]):
            with self.subTest(len(account)):
                shutil.rmtree(self.host.state, ignore_errors=True)
                (self.root / "calls.log").unlink(missing_ok=True)
                self.assertEqual(self.tick(FIXTURE_D1=json.dumps(account)), 1)
                actions = [c["action"] for c in self.calls() if c.get("name") == "foundation-map-edit-gateway"]
                self.assertNotIn("d1 migrations", actions)
                self.assertNotIn("versions upload", actions)
                failed = json.loads((self.host.state / "failed/map-edit-gateway.json").read_text())
                self.assertIn(f"D1 database {MAP_EDITS!r}", failed["error"])
                self.assertTrue((self.host.state / "workers/tile-gateway.json").exists())

    # -- what a failure does --

    def test_a_production_smoke_that_fails_rolls_production_back(self):
        hostname = production_hostname("vector_tile_gateway")
        self.assertEqual(self.tick(FIXTURE_BROKEN=hostname), 1)
        cloud = self.cloud()
        self.assertTrue(cloud["foundation-tile-gateway"]["serving"].startswith("00000000-"), "not rolled back")
        deploys = [c["args"][2] for c in self.calls()
                   if c["action"] == "versions deploy" and c["name"] == "foundation-tile-gateway"]
        self.assertEqual(len(deploys), 2)
        self.assertTrue(deploys[1].startswith("00000000-"), "the second move is not back to the old version")
        failed = json.loads((self.host.state / "failed/tile-gateway.json").read_text())
        self.assertEqual(failed["attempts"], 1)
        self.assertFalse((self.host.state / "workers/tile-gateway.json").exists())
        # The others were deployed all the same.
        self.assertTrue((self.host.state / "workers/profile-gateway.json").exists())

    def test_a_preview_smoke_that_fails_never_reaches_production(self):
        preview, production = self.names["building-gateway"]
        self.assertEqual(self.tick(FIXTURE_MONITOR_FAILS="buildings-preview.perfectory.io"), 1)
        self.assertNotIn(production, self.acted_on("versions upload"))
        self.assertTrue(self.cloud()[preview]["serving"].startswith("00000000-"), "the preview was not rolled back")
        # A wrong document is never weighed against another hostname's latency.
        self.assertEqual(len(self.monitor_reads(" building")), 1)

    def monitor_reads(self, lane):
        lines = (self.root / "monitor.log").read_text().splitlines()
        return [re.search(r"MONITOR_BASE_URL=https://(\S+)", line).group(1) for line in lines if line.endswith(lane)]

    def test_a_slow_live_hostname_the_version_did_not_slow_does_not_block_it(self):
        # 2026-10-12: the zone's Korean traffic moved edge; the unchanged production read as slowly.
        preview, production = self.names["building-gateway"]
        live = production_hostname("building_by_pnu_gateway")
        self.assertEqual(self.tick(FIXTURE_P95=json.dumps(
            {"buildings-preview.perfectory.io": [9559, 4500], live: [4000]})), 0)
        self.assertEqual(self.monitor_reads(" building"),
                         ["buildings-preview.perfectory.io", live, "buildings-preview.perfectory.io", live])
        self.assertFalse(self.cloud()[production]["serving"].startswith("00000000-"), "production was not deployed")
        self.assertIn("not this version's doing", self.output.getvalue())

    def test_a_version_slower_than_the_one_serving_is_blocked(self):
        preview, production = self.names["building-gateway"]
        live = production_hostname("building_by_pnu_gateway")
        self.assertEqual(self.tick(FIXTURE_P95=json.dumps(
            {"buildings-preview.perfectory.io": [9000, 7000], live: [4000]})), 1)
        self.assertNotIn(production, self.acted_on("versions upload"))
        self.assertTrue(self.cloud()[preview]["serving"].startswith("00000000-"), "the preview was not rolled back")
        failed = json.loads((self.host.state / "failed/building-gateway.json").read_text())
        self.assertIn("p95 7000 ms against", failed["error"])

    def test_a_monitor_that_wrote_no_report_fails_the_smoke(self):
        preview, production = self.names["building-gateway"]
        self.assertEqual(self.tick(FIXTURE_MONITOR_CRASH="buildings-preview.perfectory.io"), 1)
        self.assertNotIn(production, self.acted_on("versions upload"))
        self.assertIn("wrote no report", json.loads((self.host.state / "failed/building-gateway.json").read_text())["error"])

    def test_a_version_that_lost_a_variable_is_never_deployed(self):
        self.assertEqual(self.tick(FIXTURE_DROP="FOUNDATION_PLATFORM_CORS_ALLOWED_ORIGINS"), 1)
        self.assertEqual(self.acted_on("versions deploy"), [], "a version without its CORS value served")
        for names in self.names.values():
            self.assertTrue(self.cloud()[names[0]]["serving"].startswith("00000000-"))

    def test_a_split_deployment_is_left_to_its_canary(self):
        production = self.names["parcel-gateway"][1]
        self.assertEqual(self.tick(FIXTURE_SPLIT=production), 1)
        self.assertNotIn("foundation-parcel-gateway", self.acted_on("versions upload"))
        self.assertNotIn("foundation-parcel-gateway-preview", self.acted_on("versions upload"))

    def test_a_failed_worker_is_retried_while_behind_then_waits_for_a_change(self):
        fail = {"FIXTURE_FAIL": "versions upload:foundation-profile-gateway"}
        allowed = CONTRACT["attempts_per_change"]
        for _ in range(allowed):
            self.assertEqual(self.tick(**fail), 1)
        self.assertEqual(self.tick(**fail), 0, "a worker it gave up on alerts again")
        self.assertEqual(self.acted_on("versions upload").count("foundation-profile-gateway"), allowed)
        self.change("profile-gateway")
        self.assertEqual(self.tick(), 0)
        self.assertTrue((self.host.state / "workers/profile-gateway.json").exists())
        self.assertFalse((self.host.state / "failed/profile-gateway.json").exists())

    def test_a_fix_to_the_smokes_monitor_gets_fresh_attempts(self):
        # 2026-10-19: the parcel gateway gave up on a monitor defect (#803); the fix was in the
        # publisher's monitor code, neither the Worker's inputs nor the deployer's files.
        allowed = CONTRACT["attempts_per_change"]
        for _ in range(allowed):
            self.assertEqual(self.tick(FIXTURE_MONITOR_FAILS="parcel"), 1)
        self.assertEqual(self.tick(), 0)
        self.assertFalse((self.host.state / "workers/parcel-gateway.json").exists(), "retried after giving up")
        source = "crates/publisher/foundation-publisher-by-pnu/src/lib.rs"
        monitor = self.tree / "platforms/foundation-platform" / source
        if not monitor.exists():
            monitor.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(PLATFORM / source, monitor)
        monitor.write_text(monitor.read_text() + "// the monitor's fix\n")
        self.assertEqual(self.tick(), 0)
        self.assertTrue((self.host.state / "workers/parcel-gateway.json").exists(), "the monitor's fix did not retry")
        self.assertFalse((self.host.state / "failed/parcel-gateway.json").exists())

    def test_a_fix_to_the_deployer_gets_fresh_attempts(self):
        # 2026-10-10: map-edit failed on a deployer defect; its inputs did not change with the fix.
        fail = {"FIXTURE_FAIL": "versions upload:foundation-profile-gateway"}
        allowed = CONTRACT["attempts_per_change"]
        for _ in range(allowed):
            self.assertEqual(self.tick(**fail), 1)
        self.assertEqual(self.tick(), 0)
        self.assertFalse((self.host.state / "workers/profile-gateway.json").exists(), "tool A retried after giving up")
        tool = self.tree / "platforms/foundation-platform/scripts/deploy/worker_autodeploy.py"
        tool.write_text(tool.read_text() + "# the fix\n")
        self.assertEqual(self.tick(), 0)
        self.assertTrue((self.host.state / "workers/profile-gateway.json").exists(), "tool B did not retry")
        self.assertFalse((self.host.state / "failed/profile-gateway.json").exists())

    # -- when it does nothing --

    def test_without_the_token_file_it_is_off(self):
        self.credential.unlink()
        self.assertEqual(self.tick(), 0)
        self.assertEqual(self.calls(), [])

    def test_a_token_file_missing_a_name_is_refused_before_anything_runs_and_reported_once(self):
        self.credential.write_text("FOUNDATION_PLATFORM_WORKERS_WRITER_TOKEN=x\n")
        self.assertEqual(self.tick(), 78)
        self.assertEqual(self.calls(), [])
        self.assertEqual(self.tick(), 0, "the same refusal alerted twice")
        self.credential.write_text("FOUNDATION_PLATFORM_WORKERS_WRITER_TOKEN=x\nCLOUDFLARE_ACCOUNT_ID=y\n")
        self.assertEqual(self.tick(), 0)
        self.assertFalse((self.host.state / "refused").exists())

    def test_a_token_file_others_can_read_is_refused(self):
        self.credential.chmod(0o644)
        self.assertEqual(self.tick(), 78)
        self.assertEqual(self.calls(), [])

    def test_a_token_not_loaded_by_the_unit_is_refused(self):
        self.assertEqual(self.tick(CLOUDFLARE_ACCOUNT_ID=""), 78)
        self.assertEqual(self.calls(), [])

    def test_a_missing_monitor_file_is_refused_before_anything_runs(self):
        (self.root / "parcel-serving-monitor.env").unlink()
        self.assertEqual(self.tick(), 78)
        self.assertEqual(self.calls(), [])

    def test_the_off_switches_stop_everything(self):
        for switch in self.host.off_switches:
            with self.subTest(switch.name):
                switch.touch()
                self.assertEqual(self.tick(), 0)
                self.assertEqual(self.calls(), [])
                switch.unlink()

    def test_a_control_checkout_the_host_does_not_run_waits(self):
        (self.root / "opt/current").unlink()
        (self.root / "opt/releases" / ("b" * 40)).mkdir()
        (self.root / "opt/current").symlink_to(pathlib.Path("releases") / ("b" * 40))
        self.assertEqual(self.tick(), 0)
        self.assertEqual(self.calls(), [])

    def test_a_run_keeps_the_release_it_started_from_when_current_moves(self):
        # The host deploy no longer waits for this run (foundation-autodeploy.sh, 2026-11-21).
        self.assertEqual(self.tick(FIXTURE_MOVE_CURRENT="1"), 0)
        smoked = (self.root / "probe.log").read_text() + (self.root / "monitor.log").read_text()
        self.assertIn(str(self.root / "opt/releases" / COMMIT), smoked)
        self.assertNotIn("b" * 40, smoked)

    def test_a_config_that_names_another_worker_is_refused_before_anything_runs(self):
        entry = next(e for e in CONTRACT["workers"] if e["id"] == "tile-gateway")
        path = self.tree / "platforms/foundation-platform" / entry["service_dir"] / entry["wrangler_config"]
        config = json.loads(path.read_text())
        config["name"] = UNLISTED
        path.write_text(json.dumps(config))
        self.assertEqual(self.tick(), 65)
        self.assertEqual(self.calls(), [])
        self.assertEqual(self.cloud()[UNLISTED]["serving"], OLD.format(999))


class TheContract(unittest.TestCase):
    def test_every_wrangler_config_in_the_platform_is_listed(self):
        listed = {(e["service_dir"], e["wrangler_config"]) for e in CONTRACT["workers"]}
        found = {(path.parent.relative_to(PLATFORM).as_posix(), path.name)
                 for path in (PLATFORM / "services").glob("*/wrangler*.jsonc")}
        self.assertEqual(found, listed, "a Worker the host would never deploy, or an entry with no config")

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

    def test_its_container_is_counted_in_the_hosts_memory_budget(self):
        budget = json.loads((ROOT / "tools/host-memory-budget.contract.json").read_text(encoding="utf-8"))
        contracts = [entry["contract"] for entry in budget["one_shot_contracts"]]
        self.assertIn("platforms/foundation-platform/config/worker-deploys.contract.json", contracts)

    def test_the_wrangler_step_runs_the_pinned_node_image(self):
        images = json.loads((ROOT / "tools/technology-versions.contract.json").read_text(encoding="utf-8"))["container_images"]
        line = next(line for line in (ROOT / "tools/container-images.env").read_text().splitlines()
                    if line.startswith("WORKER_DEPLOY_IMAGE="))
        reference = line.split("=", 1)[1]
        name, digest = reference.split("@")
        self.assertEqual(images[name], digest)
        engines = json.loads((PLATFORM / "services/foundation-tile-gateway/package.json").read_text(encoding="utf-8"))["engines"]
        self.assertEqual(name, f"node:{engines['node']}-bookworm")


# pnpm in the gateway's directory: install and config:check are logged; `exec wrangler` is the fake Wrangler above.
FAKE_COREPACK = r'''#!/usr/bin/env python3
import json, os, pathlib, sys
args = sys.argv[1:]
root, tree = pathlib.Path(os.environ["FIXTURE_ROOT"]), pathlib.Path(os.environ["FIXTURE_TREE"])
here = pathlib.Path.cwd()
assert args[0] == "pnpm", args
if args[1] in ("install", "run"):
    with open(root / "calls.log", "a") as out:
        out.write(json.dumps({"action": " ".join(args[1:]), "dir": here.name}) + "\n")
    sys.exit(0)
assert args[1:3] == ["exec", "wrangler"], args
docker = [str(root / "bin/docker"), "run", "-e", "CLOUDFLARE_API_TOKEN", "-e", "CLOUDFLARE_ACCOUNT_ID",
          "-v", f"{tree}:/work", "-w", "/work/" + here.relative_to(tree).as_posix(), "image", *args]
os.execv(docker[0], docker)
'''
# The vendor's alias answers a reader; R2 lists FIXTURE_GATE_SAMPLES and serves each key as a sample naming its key.
FAKE_AWS = r'''#!/usr/bin/env python3
import json, os, pathlib, sys
args = sys.argv[1:]
root = pathlib.Path(os.environ["FIXTURE_ROOT"])
# The slots' calls (CiDeploy.mint) apart: aws.log holds the vendor's and R2's, which the by-PNU tests read.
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


class TheWorkersDeployFromCi(unittest.TestCase):
    """cloudflare-apply.yml's workers job (root ADR-0637): `worker_autodeploy.py ci` from the release's checkout."""

    host_setup = TheHostDeploysTheWorkers.setUp
    calls, cloud, acted_on = TheHostDeploysTheWorkers.calls, TheHostDeploysTheWorkers.cloud, TheHostDeploysTheWorkers.acted_on

    def setUp(self):
        self.host_setup()
        for name, body in (("corepack", FAKE_COREPACK), ("aws", FAKE_AWS)):
            (self.bin / name).write_text(body)
            (self.bin / name).chmod(0o755)
        (self.tree / "platforms/foundation-platform/scripts/ops/by-pnu-edge-probe.py").write_text(FAKE_PROBE)
        shutil.copy(PLATFORM / "config/aws-platform.contract.json", self.tree / "platforms/foundation-platform/config")
        self.git("init", "-q", "-b", "main")
        self.commit()

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.tree), "-c", "user.name=t", "-c", "user.email=t@example.test", *args],
                              check=True, capture_output=True, text=True).stdout.strip()

    def commit(self):
        self.git("add", "-A", "--", ".", ":(exclude,glob)**/autodeploy.*")  # the run's derived D1 config is not the tree's
        self.git("commit", "-q", "--allow-empty", "-m", "change")
        return self.git("rev-parse", "HEAD")

    def ci(self, **env):
        saved = dict(os.environ)
        os.environ.update({"PATH": f"{self.bin}:{saved['PATH']}", "FIXTURE_ROOT": str(self.root), "FIXTURE_TREE": str(self.tree),
                           "CLOUDFLARE_API_TOKEN": "x", "FOUNDATION_PLATFORM_WORKERS_WRITER_TOKEN": "x",
                           "CLOUDFLARE_ACCOUNT_ID": "y", "GITHUB_RUN_ID": "7", "FIXTURE_D1": json.dumps(D1_ACCOUNT),
                           "FIXTURE_GATE_SAMPLES": json.dumps(SAMPLES), **env})
        self.output = io.StringIO()
        try:
            with contextlib.redirect_stdout(self.output):
                return autodeploy.run_ci(self.tree)
        finally:
            os.environ.clear()
            os.environ.update(saved)

    def probes(self):
        path = self.root / "probe.log"
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

    def test_the_first_run_deploys_every_listed_worker_naming_the_commit_on_its_version(self):
        head = self.git("rev-parse", "HEAD")
        self.assertEqual(self.ci(), 0, self.output.getvalue())
        listed = {name for names in self.names.values() for name in names}
        self.assertEqual(set(self.acted_on("versions deploy")), listed)
        cloud = self.cloud()
        # The Workers a slot is minted for (collect.minted_source_secrets: the map-edit gateway's tokens, and the
        # load-test tokens of the tile and by-PNU Workers, W139b) carry the slot versions on their message.
        aws = json.loads((PLATFORM / "config/aws-platform.contract.json").read_text(encoding="utf-8"))
        minting = {autodeploy._pointer(GATEWAYS, entry["gateway"])["worker_name"]
                   for entry in aws["collect"]["minted_source_secrets"].values()}
        for name in listed - minting:
            self.assertEqual(cloud[name]["messages"][cloud[name]["serving"]], f"autodeploy {head}", name)
        for name in minting:
            self.assertRegex(cloud[name]["messages"][cloud[name]["serving"]], rf"^autodeploy {head} minted [0-9a-f]{{12}}$", name)
        self.assertEqual(cloud[UNLISTED]["serving"], OLD.format(999))
        self.assertIn({"action": "install --frozen-lockfile", "dir": "foundation-tile-gateway"}, self.calls())
        self.assertFalse((self.root / "monitor.log").exists(), "the serving monitor stays on the host")
        self.assertFalse((self.host.state).exists(), "CI keeps no state: the serving version is the record")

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
                                       if served["worker"] in self.names["parcel-gateway"] + self.names["building-gateway"]},
                         "unit-price, not cut over, is held to its capabilities only")
        self.assertEqual(probed[parcel]["samples"], {
            "FOUNDATION_PLATFORM_PARCEL_BY_PNU_SERVING_MONITOR_SAMPLE_PATH": [SAMPLES[1]],
            "FOUNDATION_PLATFORM_BUILDING_BY_PNU_SERVING_MONITOR_SAMPLE_PATH": [SAMPLES[2]]})
        calls = [json.loads(line) for line in (self.root / "aws.log").read_text().splitlines()]
        invoke = calls[0]["args"]
        self.assertEqual(invoke[invoke.index("--function-name") + 1], "perfectory-platform-r2-vend:by-pnu-smoke")
        self.assertEqual(json.loads(invoke[invoke.index("--payload") + 1]),
                         {"call": "credentials", "lane": "by-pnu-smoke", "run_id": "7"})
        self.assertEqual({call["key"] for call in calls[1:]}, {"reader-key"}, "R2 is read with the vended reader only")
        self.assertIn("the unit-price lane has no gate sample", self.output.getvalue())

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

    def test_the_host_unit_is_off(self):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            self.assertEqual(autodeploy.main([]), 0)
        self.assertIn("off: the Workers deploy from GitHub Actions", output.getvalue())
        self.assertEqual(self.calls(), [])


if __name__ == "__main__":
    unittest.main()
