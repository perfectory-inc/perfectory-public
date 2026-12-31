"""measure/stack/prepare.py's stack (the released images, a member signed in, ten thousand synthetic listings), then our questions
in the place of its own: what a listing's writes cost, what a connection holds, a crowd, and two copies of the service that
change one listing at once. Production's sizes: two connections a copy, the database's own memory settings."""
import pathlib
import subprocess
import sys

root = pathlib.Path(__file__).resolve().parents[2]
subprocess.run([sys.executable, str(root / "measure/stack/prepare.py"), sys.argv[1]], check=True)
path = root / "e2e/measured.sh"
flow = path.read_text(encoding="utf-8")


def change(old, new):
    global flow
    assert flow.count(old) == 1, (flow.count(old), old)
    flow = flow.replace(old, new)


change('"-c", "pg_stat_statements.max=10000"]})}\' \\',
       '"-c", "pg_stat_statements.max=10000", "-c", "shared_buffers=512MB", "-c", "effective_cache_size=1GB", "-c", "work_mem=4MB",\n'
       '                     "-c", "max_connections=150"]}\n'
       '  | .["listing-api"].environment = {FOUNDATION_PLATFORM_LISTING_API_DB_MAX_CONNECTIONS: "2"})}\' \\')
# What the released build may do to the tables, as they are before the fix's migrations.
grants = "platforms/foundation-platform/infra/aws-base/foundation-runtime-grants-aws.sql"
(root / "measure/crowd/released-grants.sql").write_bytes(subprocess.run(["git", "show", f"2cd19bb27c:{grants}"], cwd=root, check=True, capture_output=True).stdout)
change('"$base/foundation-runtime-grants-aws.sql" | sql foundation_migrator foundation', '"$root/measure/crowd/released-grants.sql" | sql foundation_migrator foundation')
start, end = 'python3 "$measure/ask.py" idle\n', '(cd "$here" && pnpm exec playwright test cost.spec.ts --project chrome)\n'
assert flow.count(start) == flow.count(end) == 1
before, rest = flow.split(start)
after = rest.split(end)[1]
flow = before + """sql "$DB_ADMIN" foundation --set many=10000 <"$measure/listings.sql"
compose up --detach --wait --no-recreate --scale listing-api=2 listing-api
echo "== the released one"
sudo --preserve-env python3 "$root/measure/crowd/crowd.py" writes mixed crowds said
echo "== the fix: its migrations, its grants, its build"
for migration in 20270101275000 20270101276000 20270101290000 20270101291000; do sql foundation_migrator foundation --single-transaction <"$(ls "$platform/migrations/$migration"_*.sql)"; done
cat "$platform/infra/compose/grant-foundation-runtime.sql" "$base/foundation-runtime-grants-aws.sql" | sql foundation_migrator foundation
sudo --preserve-env python3 "$root/measure/crowd/crowd.py" fixed writes mixed crowds overlaps said
""" + after
path.write_text(flow, encoding="utf-8", newline="\n")
