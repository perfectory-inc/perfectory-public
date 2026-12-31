"""What the Dagster daemon and the code server use while no run is asked for: the released images, the instance and the
workspace of AWS, on a database of their own, every sensor and schedule as the code declares it. Three daemons at once, each
with its database: as it runs now, with its freshness loop every ten minutes, and with its queue and event loops slower too.
usage: daemon.py <directory> [seconds watched, 240]"""
import json
import pathlib
import re
import subprocess
import sys
import time

OUT, WATCHED = pathlib.Path(sys.argv[1]), int(sys.argv[2]) if len(sys.argv) > 2 else 240
ROOT = pathlib.Path(__file__).resolve().parents[2]
DEPLOY, AWS = ROOT / "platforms/foundation-platform/orchestration/deploy", ROOT / "platforms/foundation-platform/infra/aws"
KINDS = {"now": ({}, 5), "freshness": ({"FRESHNESS_DAEMON_INTERVAL_SECONDS": "600"}, 5),
         "slower": ({"FRESHNESS_DAEMON_INTERVAL_SECONDS": "600", "DAGSTER_EVENT_LOG_CONSUMER_DAEMON_INTERVAL_SECONDS": "60"}, 20)}


def run(*args, check=True):
    done = subprocess.run(args, capture_output=True, text=True)
    if check and done.returncode:
        raise SystemExit(f"{args[:6]}: {done.stderr[-1500:]}")
    return done.stdout.strip()


def cpu(container):
    of = pathlib.Path(f"/sys/fs/cgroup/system.slice/docker-{run('docker', 'inspect', '--format', '{{.Id}}', container)}.scope")
    return int(re.search(r"usage_usec (\d+)", (of / "cpu.stat").read_text())[1]) / 1e6, int((of / "memory.current").read_text()) / 1e6


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    OUT.chmod(0o777)
    images = dict(line.split()[::2] for line in run("python3", str(ROOT / "scripts/deploy/aws-release-images.py"), "--newest").splitlines())
    postgres = next(images[name] for name in images if "postgres" in name)
    for image in (images["dagster"], images["code-location"], postgres):
        run("bash", str(ROOT / "scripts/ci/docker-pull.sh"), image)
    run("docker", "network", "create", "idle")
    run("docker", "run", "-d", "--name", "db", "--network", "idle", "-e", "POSTGRES_PASSWORD=synthetic", postgres)
    while subprocess.run(["docker", "exec", "db", "pg_isready", "-h", "127.0.0.1", "-U", "postgres"], capture_output=True).returncode:
        time.sleep(1)
    settings = (DEPLOY / "dagster.yaml").read_text()
    # The runs' launcher asks AWS; nothing is launched here. The rest is AWS's.
    settings = re.sub(r"\nrun_launcher:\n(?:[ #].*\n|\n)*", "\n", settings).replace("sslmode: verify-full", "sslmode: disable")
    base = {"DAGSTER_PG_HOST": "db", "DAGSTER_PG_PORT": "5432", "DAGSTER_PG_USERNAME": "postgres", "DAGSTER_PG_PASSWORD": "synthetic"}

    def start(name, image, more, database, dequeue, *command, aliases=()):
        yaml = OUT / f"{name}.yaml"
        yaml.write_text(settings.replace("  config:\n    # The code server is one Spot", f"  config:\n    dequeue_interval_seconds: {dequeue}\n    # The code server is one Spot"))
        assert f"dequeue_interval_seconds: {dequeue}" in yaml.read_text()
        environment = [each for key, value in (base | {"DAGSTER_PG_DB": database} | more).items() for each in ("-e", f"{key}={value}")]
        run("docker", "run", "-d", "--name", name, "--network", "idle", *[each for alias in aliases for each in ("--network-alias", alias)],
            "-v", f"{yaml}:/opt/dagster/home/dagster.yaml:ro", "-v", f"{pathlib.Path(__file__).parent}:/m:ro", "-v", f"{OUT}:/out", *environment, image, *command)

    for kind in ("code", *KINDS):
        run("docker", "exec", "db", "createdb", "-U", "postgres", kind)
    location = re.search(r"host: (\S+)\n\s+port: (\d+)\n\s+location_name: (\S+)", (DEPLOY / "workspace.yaml").read_text())
    contract = json.loads((ROOT / "platforms/foundation-platform/config/aws-platform.contract.json").read_text())
    file = contract["dagster"]["code_locations"][location[3]]["python_file"]
    began = time.monotonic()
    start("code-server", images["code-location"], {"DAGSTER_CURRENT_IMAGE": "synthetic", "DAGSTER_ALARM_TOPIC_ARN": "arn:aws:sns:ap-northeast-2:000000000000:none"},
          "code", 5, "dagster", "code-server", "start", "--host", "0.0.0.0", "--port", location[2], "--python-file", file, "--location-name", location[3], aliases=[location[1]])
    check = (AWS / "code-server-check.py").read_text()
    while subprocess.run(["docker", "exec", "code-server", "python", "-c", check, location[2]], capture_output=True).returncode:
        time.sleep(3)
        if time.monotonic() - began > 400:
            raise SystemExit(run("docker", "logs", "--tail", "60", "code-server"))
    print(f"the code server is up after {time.monotonic() - began:.0f} s and {cpu('code-server')[0]:.0f} s of CPU", flush=True)
    for kind, (more, dequeue) in KINDS.items():
        start(f"daemon-{kind}", images["dagster"], more | {"SAMPLES": f"/out/{kind}.json"}, kind, dequeue, "python", "-P", "/m/sampled.py")
    # The first look at everything (tables, every asset's first freshness) is not the idle.
    time.sleep(150)
    names = ["code-server", "db", *[f"daemon-{kind}" for kind in KINDS]]
    before = {name: cpu(name) for name in names}
    first = {kind: json.loads((OUT / f"{kind}.json").read_text()) for kind in KINDS}
    time.sleep(WATCHED)
    for name in names:
        used, held = cpu(name)
        print(f"{name}: {(used - before[name][0]) * 60 / WATCHED:.2f} s of CPU a minute, {held:.0f} MB", flush=True)
    for kind in KINDS:
        last = json.loads((OUT / f"{kind}.json").read_text())
        minutes = (last["at"] - first[kind]["at"]) / 60
        print(f"\n== {kind}: {(last['process'] - first[kind]['process']) / 1e9 / minutes:.2f} s of CPU a minute, the sampler's own {(last['sampler'] - first[kind]['sampler']) / 1e9 / minutes:.2f}")
        for thread, spent in sorted(last["threads"].items(), key=lambda each: -(each[1] - first[kind]["threads"].get(each[0], 0))):
            each = (spent - first[kind]["threads"].get(thread, 0)) / 1e9 / minutes
            if each < 0.02:
                continue
            print(f"-- {thread}: {each:.2f} s a minute")
            if kind == "slower":
                continue
            for told, top in (("within", 26), ("own", 8)):
                rows = [(name.split("\t")[1], (value - first[kind][told].get(name, 0)) / 1e9 / minutes) for name, value in last[told].items() if name.startswith(thread + "\t")]
                for name, value in sorted(rows, key=lambda row: -row[1])[:top]:
                    if value >= each * 0.05:
                        print(f"   {told} {value:.2f} {name}")
    # The health check of AWS, asked every minute there.
    asked = (AWS / "daemon-check.py").read_text().replace("verify-full", "disable")
    began, _ = cpu("daemon-slower")
    at = time.monotonic()
    for _ in range(10):
        run("docker", "exec", "daemon-slower", "python", "-c", asked)
    print(f"\nthe daemon's health check: {(cpu('daemon-slower')[0] - began) / 10:.3f} s of CPU each (with the daemon's own in {time.monotonic() - at:.0f} s)")
    print(run("docker", "exec", "db", "psql", "-U", "postgres", "-d", "now", "-Atc",
              "SELECT 'instigators ' || count(*) FROM instigators; SELECT 'assets ' || count(*) FROM asset_keys; SELECT 'events ' || count(*) FROM event_logs"))
    print(run("docker", "logs", "--tail", "15", "daemon-now")[-3000:])


main()
