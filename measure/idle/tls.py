"""What the Dagster daemon, the code server and the database use while no run is asked for, with the database reached as on
AWS (TLS, the server's certificate checked), one setting after another on one database. usage: tls.py <directory> [seconds, 150]"""
import json
import pathlib
import re
import subprocess
import sys
import time

OUT, WATCHED = pathlib.Path(sys.argv[1]), int(sys.argv[2]) if len(sys.argv) > 2 else 660
ROOT = pathlib.Path(__file__).resolve().parents[2]
DEPLOY, AWS = ROOT / "platforms/foundation-platform/orchestration/deploy", ROOT / "platforms/foundation-platform/infra/aws"
# name -> (sslmode, whether each storage looks for its tables when it is made)
# As on AWS first: a database with no table yet gets them only from a storage that looks for them.
KINDS = {"TLS, as on AWS": ("verify-full", True), "TLS, tables not looked for": ("verify-full", False)}


def run(*args, check=True, **more):
    done = subprocess.run(args, check=False, capture_output=True, text=True, **more)
    if check and done.returncode:
        raise SystemExit(f"{args[:6]}: {done.stderr[-1500:]}")
    return done.stdout.strip()


def cpu(container):
    of = pathlib.Path(f"/sys/fs/cgroup/system.slice/docker-{run('docker', 'inspect', '--format', '{{.Id}}', container)}.scope")
    return int(re.search(r"usage_usec (\d+)", (of / "cpu.stat").read_text())[1]) / 1e6


def sql(text):
    return run("docker", "exec", "db", "psql", "-U", "postgres", "-d", "dagster", "-Atc", text)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    OUT.chmod(0o777)
    images = dict(line.split()[::2] for line in run("python3", str(ROOT / "scripts/deploy/aws-release-images.py"), "--newest").splitlines())
    postgres = next(images[name] for name in images if "postgres" in name)
    pulls = [subprocess.Popen(["bash", str(ROOT / "scripts/ci/docker-pull.sh"), image]) for image in (images["dagster"], images["code-location"], postgres)]
    assert not any(each.wait() for each in pulls)
    keys = OUT / "keys"
    keys.mkdir()
    # A root of 2048 bits signs the server's, as RDS's does.
    run("openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "2", "-keyout", str(keys / "root.key"), "-out", str(keys / "root.pem"), "-subj", "/CN=synthetic root")
    run("openssl", "req", "-newkey", "rsa:2048", "-nodes", "-keyout", str(keys / "db.key"), "-out", str(keys / "db.csr"), "-subj", "/CN=db", "-addext", "subjectAltName=DNS:db")
    run("openssl", "x509", "-req", "-in", str(keys / "db.csr"), "-CA", str(keys / "root.pem"), "-CAkey", str(keys / "root.key"), "-days", "2", "-copy_extensions", "copy", "-out", str(keys / "db.pem"))
    run("docker", "network", "create", "idle")
    run("docker", "run", "-d", "--name", "db", "--network", "idle", "-e", "POSTGRES_PASSWORD=synthetic", "-v", f"{keys}:/keys:ro", "--entrypoint", "sh", postgres, "-c",
        "cp /keys/db.key /db.key && chown postgres /db.key && chmod 600 /db.key && exec docker-entrypoint.sh postgres -c ssl=on -c ssl_cert_file=/keys/db.pem -c ssl_key_file=/db.key "
        "-c shared_preload_libraries=pg_stat_statements")
    while subprocess.run(["docker", "exec", "db", "pg_isready", "-h", "127.0.0.1", "-U", "postgres"], check=False, capture_output=True).returncode:
        time.sleep(1)
    run("docker", "exec", "db", "createdb", "-U", "postgres", "dagster")
    run("docker", "exec", "db", "createdb", "-U", "postgres", "code")
    sql("CREATE EXTENSION pg_stat_statements")
    settings = (DEPLOY / "dagster.yaml").read_text()
    # The runs' launcher asks AWS; nothing is launched here. The rest is AWS's.
    settings = re.sub(r"\nrun_launcher:\n(?:[ #].*\n|\n)*", "\n", settings)
    base = {"DAGSTER_PG_HOST": "db", "DAGSTER_PG_PORT": "5432", "DAGSTER_PG_USERNAME": "postgres", "DAGSTER_PG_PASSWORD": "synthetic", "PGSSLROOTCERT": "/root.pem"}

    def start(name, image, more, database, ssl, looks, *command, aliases=()):
        yaml = OUT / f"{name}.yaml"
        text = settings.replace("sslmode: verify-full", f"sslmode: {ssl}")
        if not looks:
            text = text.replace("  postgres:\n    postgres_db:", "  postgres:\n    should_autocreate_tables: false\n    postgres_db:")
            assert "should_autocreate_tables" in text
        yaml.write_text(text)
        environment = [each for key, value in (base | {"DAGSTER_PG_DB": database} | more).items() for each in ("-e", f"{key}={value}")]
        run("docker", "run", "-d", "--name", name, "--network", "idle", *[each for alias in aliases for each in ("--network-alias", alias)],
            "-v", f"{yaml}:/opt/dagster/home/dagster.yaml:ro", "-v", f"{keys}/root.pem:/root.pem:ro", *environment, image, *command)

    location = re.search(r"host: (\S+)\n\s+port: (\d+)\n\s+location_name: (\S+)", (DEPLOY / "workspace.yaml").read_text())
    contract = json.loads((ROOT / "platforms/foundation-platform/config/aws-platform.contract.json").read_text())
    file = contract["dagster"]["code_locations"][location[3]]["python_file"]
    began = time.monotonic()
    start("code-server", images["code-location"], {"DAGSTER_CURRENT_IMAGE": "synthetic", "DAGSTER_ALARM_TOPIC_ARN": "arn:aws:sns:ap-northeast-2:000000000000:none"},
          "code", "verify-full", True, "dagster", "code-server", "start", "--host", "0.0.0.0", "--port", location[2], "--python-file", file, "--location-name", location[3], aliases=[location[1]])
    check = (AWS / "code-server-check.py").read_text()
    while subprocess.run(["docker", "exec", "code-server", "python", "-c", check, location[2]], check=False, capture_output=True).returncode:
        time.sleep(3)
        if time.monotonic() - began > 400:
            raise SystemExit(run("docker", "logs", "--tail", "60", "code-server"))
    print(f"the code server is up after {time.monotonic() - began:.0f} s", flush=True)
    for nth, (kind, (ssl, looks)) in enumerate(KINDS.items()):
        start("daemon", images["dagster"], {}, "dagster", ssl, looks, "dagster-daemon", "run", "-w", "/opt/dagster/workspace.yaml")
        # The first look at everything (tables, every asset's first freshness) is not the rest.
        time.sleep(150)
        sql("SELECT pg_stat_statements_reset()")
        names = ["daemon", "code-server", "db"]
        before, opened, at = {name: cpu(name) for name in names}, int(sql("SELECT sessions FROM pg_stat_database WHERE datname = 'dagster'")), time.monotonic()
        time.sleep(WATCHED)
        minutes = (time.monotonic() - at) / 60
        used = {name: (cpu(name) - before[name]) / minutes for name in names}
        print(f"\n== {kind}: " + ", ".join(f"{name} {value:.2f}" for name, value in used.items()) + f" s of CPU a minute; {(int(sql('SELECT sessions FROM pg_stat_database WHERE datname = ' + repr('dagster'))) - opened) / minutes:.0f} connections opened a minute", flush=True)
        print(sql("SELECT calls, round(total_exec_time::numeric, 1), left(regexp_replace(query, '\\s+', ' ', 'g'), 130) FROM pg_stat_statements ORDER BY calls DESC LIMIT 12"), flush=True)
        print(run("docker", "logs", "--tail", "3", "daemon")[-600:])
        run("docker", "rm", "--force", "daemon")


main()
