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
start, end = 'python3 "$measure/ask.py" idle\n', '(cd "$here" && pnpm exec playwright test cost.spec.ts --project chrome)\n'
assert flow.count(start) == flow.count(end) == 1
before, rest = flow.split(start)
after = rest.split(end)[1]
flow = before + """sql "$DB_ADMIN" foundation --set many=10000 <"$measure/listings.sql"
compose up --detach --wait --no-recreate --scale listing-api=2 listing-api
sudo --preserve-env python3 "$root/measure/crowd/crowd.py" caches said
""" + after
path.write_text(flow, encoding="utf-8", newline="\n")
