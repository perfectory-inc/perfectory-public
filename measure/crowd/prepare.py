"""e2e/run.sh on this branch's own images until its members have listed, then our questions in the place of the rest: what the
listing service costs as it was before the answers were kept (that build, the triggers off) and as it is. Production's sizes:
two connections a copy, the database's own memory settings. Writes e2e/measured.sh."""
import pathlib

root = pathlib.Path(__file__).resolve().parents[2]
flow = (root / "e2e/run.sh").read_text(encoding="utf-8")


def change(old, new):
    global flow
    assert flow.count(old) == 1, (flow.count(old), old)
    flow = flow.replace(old, new)


change("""  | {services: map_values({healthcheck: {test: ., interval: "3s", timeout: "5s", retries: 60}})}' \\""",
       """  | {services: map_values({healthcheck: {test: ., interval: "15s", timeout: "10s", retries: 60, start_period: "300s", start_interval: "3s"}})}
  | .services.db = {command: ["postgres", "-c", "ssl=on", "-c", "ssl_cert_file=/e2e/db.pem", "-c", "ssl_key_file=/db.key",
      "-c", "shared_preload_libraries=pg_stat_statements", "-c", "pg_stat_statements.max=10000", "-c", "pg_stat_statements.track_planning=on", "-c", "shared_buffers=512MB",
      "-c", "effective_cache_size=1GB", "-c", "work_mem=4MB", "-c", "max_connections=150"]}
  | .services["listing-api"].environment = {FOUNDATION_PLATFORM_LISTING_API_DB_MAX_CONNECTIONS: "2"}' \\""")
change('(cd "$here" && pnpm test)\n', """(cd "$here" && pnpm exec playwright test listing.spec.ts --project chrome)
echo "== what each question costs"
measure="$root/measure/crowd"
sql "$DB_ADMIN" postgres <<<'CREATE EXTENSION IF NOT EXISTS pg_stat_statements'
export COOKIES="$RUN/cookies.json"
(cd "$here" && pnpm exec playwright test cookies.spec.ts --project chrome)
sql "$DB_ADMIN" foundation --set many=10000 <"$measure/listings.sql"
sudo --preserve-env python3 "$measure/crowd.py" before reads writes crowds repeats
sudo --preserve-env python3 "$measure/crowd.py" after reads writes crowds repeats
sudo --preserve-env python3 "$measure/crowd.py" before crowds repeats
sudo --preserve-env python3 "$measure/crowd.py" after crowds repeats said
exit 0
""")
(root / "e2e/measured.sh").write_text(flow, encoding="utf-8", newline="\n")
