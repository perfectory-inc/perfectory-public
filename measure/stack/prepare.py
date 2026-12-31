"""e2e/run.sh until its members have listed, written and been answered, then our questions: AWS's own intervals of the health
checks, statements counted by the database, and what comes after the flow left out. Writes e2e/measured.sh and the images' names."""
import json
import pathlib
import subprocess
import sys

root = pathlib.Path(__file__).resolve().parents[2]
flow = (root / "e2e/run.sh").read_text(encoding="utf-8")


def change(old, new):
    global flow
    assert flow.count(old) == 1, (flow.count(old), old)
    flow = flow.replace(old, new)


change("""jq '{services: (.ecs.health_checks | map_values({healthcheck: {test: ., interval: "3s", timeout: "5s", retries: 60}}))}' \\""",
       """jq '{services: (.ecs.health_checks
  | map_values({healthcheck: {test: ., interval: "15s", timeout: "10s", retries: 60, start_period: "300s", start_interval: "3s"}})
  | .zitadel.healthcheck.interval = "60s"
  | .db = {command: ["postgres", "-c", "ssl=on", "-c", "ssl_cert_file=/e2e/db.pem", "-c", "ssl_key_file=/db.key",
                     "-c", "shared_preload_libraries=pg_stat_statements", "-c", "pg_stat_statements.max=10000"]})}' \\""")
change('(cd "$here" && pnpm test)\n', """(cd "$here" && pnpm exec playwright test listing.spec.ts --project chrome)
echo "== what each question costs"
measure="$root/measure/stack"
sql "$DB_ADMIN" postgres <<<'CREATE EXTENSION IF NOT EXISTS pg_stat_statements'
export COOKIES="$RUN/cookies.json" MEASURED="$RUN/measured"
mkdir "$MEASURED"
(cd "$here" && pnpm exec playwright test cookies.spec.ts --project chrome)
python3 "$measure/ask.py" idle
sql "$DB_ADMIN" foundation --set many=10000 <"$measure/listings.sql"
python3 "$measure/ask.py"
python3 "$measure/profile.py"
(cd "$here" && pnpm exec playwright test cost.spec.ts --project chrome)
exit 0
""")
(root / "e2e/measured.sh").write_text(flow, encoding="utf-8", newline="\n")
names = {}
for line in subprocess.run([sys.executable, str(root / "scripts/deploy/aws-release-images.py"), "--newest"], check=True, capture_output=True, text=True).stdout.splitlines():
    name, platform, reference = line.split()
    if platform == "linux/arm64":
        names[name] = reference
pathlib.Path(sys.argv[1]).write_text(json.dumps(names))
