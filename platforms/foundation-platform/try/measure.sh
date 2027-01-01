#!/usr/bin/env bash
# The daemon with the location's real definitions on a real Postgres, no way out of the machine and no run started.
set -euo pipefail
way="$1" paused="$2" cpus="$3" memory="$4"
warm=330 window=420
P="$PWD/platforms/foundation-platform"
W="$(mktemp -d)"
chmod 755 "$W"
python3 - "$P/config/aws-platform.contract.json" "$paused" <<'PY'
import json, sys
path, paused = sys.argv[1:]
contract = json.load(open(path, encoding="utf-8"))
contract["dagster"]["automation"]["paused"] = paused == "true"
json.dump(contract, open(path, "w", encoding="utf-8"), ensure_ascii=False, indent=2)
PY
docker build --quiet --tag dagster:t --file "$P/orchestration/deploy/Dockerfile.aws-dagster" "$P"
docker run --rm -v "$P:/p:ro" -v "$W:/w" --user root dagster:t python -c '
import yaml
d = yaml.safe_load(open("/p/orchestration/deploy/dagster.yaml"))
d.pop("run_launcher"); d.pop("run_monitoring")
d["storage"]["custom"]["config"]["postgres_db"]["params"]["sslmode"] = "disable"
d["concurrency"]["runs"]["max_concurrent_runs"] = 0
yaml.safe_dump(d, open("/w/dagster.yaml", "w"))
open("/w/check.py", "w").write(open("/p/infra/aws/daemon-check.py").read().replace("verify-full", "disable"))'
docker run --rm --user root -v "$P:/platform" -e PYTHONPATH=/platform/orchestration dagster:t \
  python -m foundation_dagster.code_versions --write /platform/orchestration/foundation_dagster/code-versions.json
sudo chmod -R a+rX "$W" "$P"
docker network create --internal bench >/dev/null
docker run -d --name pg --network bench --network-alias database -e POSTGRES_HOST_AUTH_METHOD=trust -e POSTGRES_USER=dagster \
  postgres:17-alpine@sha256:84962f84a57fd2e6333de040999ad81cb6497e10bbf428579955fec06c5db325 \
  -c max_connections=150 -c shared_preload_libraries=pg_stat_statements >/dev/null
until docker exec pg pg_isready -q -h 127.0.0.1 -U dagster; do sleep 1; done
q() { docker exec pg psql -U dagster -At -F ' ' -c "$1"; }
q 'CREATE EXTENSION pg_stat_statements' >/dev/null
of() { docker exec "$1" sh -c "grep -E '^$2 ' /sys/fs/cgroup/cpu.stat" | cut -d' ' -f2; }
# Who is connected, twenty times a second, beside everything; what that and an idle server cost is the floor.
sample() {
  { echo '\pset format unaligned'; echo '\pset tuples_only on'
    echo "SELECT 'at', coalesce(client_addr::text, 'here'), count(*), count(*) FILTER (WHERE state <> 'idle') FROM pg_stat_activity WHERE backend_type = 'client backend' AND pid <> pg_backend_pid() GROUP BY client_addr \\watch i=0.05 c=100000"
  } | docker exec -i pg psql -U dagster -q >"$W/samples" 2>&1 || true
}
sample &
sleep 5
before=$(of pg usage_usec); sleep 30; floor=$(( ($(of pg usage_usec) - before) * 2 ))
echo "floor pg_cpu_ms_a_minute $((floor / 1000))"
settings=(-e DAGSTER_PG_HOST=database -e DAGSTER_PG_PORT=5432 -e DAGSTER_PG_DB=dagster -e DAGSTER_PG_USERNAME=dagster -e DAGSTER_PG_PASSWORD=x
  -e AWS_DEFAULT_REGION=ap-northeast-2 -e AWS_EC2_METADATA_DISABLED=true -e DAGSTER_DISABLE_TELEMETRY=1 -v "$W/dagster.yaml:/opt/dagster/home/dagster.yaml:ro")
docker run -d --name code --network bench --network-alias foundation-aws.perfectory-platform.internal "${settings[@]}" \
  -v "$P:/opt/foundation-platform/current:ro" -e PYTHONPATH=/opt/foundation-platform/current/orchestration \
  -e DAGSTER_ALARM_TOPIC_ARN=arn:aws:sns:ap-northeast-2:000000000000:stand-in -e AWS_ACCESS_KEY_ID=x -e AWS_SECRET_ACCESS_KEY=x \
  dagster:t dagster code-server start --host 0.0.0.0 --port 4000 --module-name foundation_dagster.definitions >/dev/null
for _ in $(seq 60); do docker logs code 2>&1 | grep -q 'Started Dagster code server' && break; sleep 3; done
docker logs code 2>&1 | tail -3
keep=()
every=60
case "$way" in
  "") ;;
  hook) keep=(-e TRY_HOOK=1); every=300 ;;
  *) keep=(-e "DAGSTER_DAEMON_PG_CONNECTIONS=$way"); every=300 ;;
esac
docker run -d --name daemon --network bench --cpus "$cpus" --memory "$memory" --memory-swap "$memory" "${settings[@]}" "${keep[@]}" -v "$W/check.py:/check.py:ro" \
  dagster:t dagster-daemon run -w /opt/dagster/workspace.yaml >/dev/null
( while sleep "$every"; do docker exec daemon python -c "$(cat "$W/check.py")" >/dev/null 2>&1 && echo ok || echo bad; done >"$W/checks" ) &
sleep "$warm"
names=(pg:usage_usec daemon:usage_usec daemon:throttled_usec daemon:nr_throttled code:usage_usec)
declare -A was
for name in "${names[@]}"; do was[$name]=$(of "${name%%:*}" "${name##*:}"); done
q 'SELECT pg_stat_statements_reset()' >/dev/null
read -r sessions commits < <(q "SELECT sessions, xact_commit FROM pg_stat_database WHERE datname = 'dagster'")
q 'CREATE TABLE began AS SELECT localtimestamp AS at' >/dev/null
lines=$(wc -l <"$W/samples")
sleep "$window"
echo "window_seconds $window way ${way:-now} paused $paused cpus $cpus"
for name in "${names[@]}"; do echo "a_minute $name $(( ($(of "${name%%:*}" "${name##*:}") - was[$name]) * 60 / window / 1000 )) (ms, or thousandths)"; done
read -r sessions_now commits_now < <(q "SELECT sessions, xact_commit FROM pg_stat_database WHERE datname = 'dagster'")
echo "a_minute new_connections $(( (sessions_now - sessions) * 60 / window )) commits $(( (commits_now - commits) * 60 / window ))"
address() { docker inspect -f '{{.NetworkSettings.Networks.bench.IPAddress}}' "$1"; }
for name in daemon code; do
  tail -n +"$lines" "$W/samples" | awk -F'|' -v who="$(address $name)" -v name=$name '$1=="at" && index($2, who)==1 {n++; if ($3>most) most=$3; if ($4>busy) busy=$4; s+=$3} END {print "connections", name, "most", most+0, "most_at_work", busy+0, "samples_with_any", n+0, "average", (n? s/n : 0)}'
done
echo "-- statements"; q "SELECT calls, round(total_exec_time::numeric,0), left(regexp_replace(query, '\s+', ' ', 'g'), 110) FROM pg_stat_statements ORDER BY calls DESC LIMIT 8"
echo "-- all statements"; q "SELECT sum(calls), round(sum(total_exec_time)::numeric,0) FROM pg_stat_statements"
echo "-- ticks"; q "SELECT status, count(*), round(avg(extract(epoch FROM update_timestamp - timestamp))::numeric, 2), round(max(extract(epoch FROM update_timestamp - timestamp))::numeric, 2) FROM job_ticks WHERE timestamp > (SELECT at FROM began) GROUP BY 1"
echo "-- beats"; q "SELECT daemon_type, round(extract(epoch FROM localtimestamp - timestamp)) FROM daemon_heartbeats ORDER BY 1"
echo "-- runs"; q "SELECT status, count(*) FROM runs GROUP BY 1"
echo "checks $(sort "$W/checks" | uniq -c | tr '\n' ' ')"
docker exec daemon cat /sys/fs/cgroup/memory.stat | grep -E "^(anon|file|inactive_file) " | tr "\n" " "; echo
echo "memory_peak_mb $(( $(docker exec daemon cat /sys/fs/cgroup/memory.peak) / 1048576 ))"
told() { docker logs daemon 2>&1 | grep -cE "$1" || true; }
echo "log errors $(told 'Caught (an )?error|Failed to add heartbeat') retried_connections $(told 'Retrying failed database connection') pool_full $(told 'QueuePool limit')"
docker logs daemon 2>&1 | grep -E 'Caught an? error|Error|Exception' | sort | uniq -c | sort -rn | head -5 | cut -c1-200
echo "-- the database restarts"
started="$(docker inspect -f '{{.State.StartedAt}}' daemon)"
docker restart -t 5 pg >/dev/null
until docker exec pg pg_isready -q -h 127.0.0.1 -U dagster; do sleep 1; done
q 'UPDATE began SET at = localtimestamp' >/dev/null
sleep 100
echo "-- beats since (seconds since the restart's end; negative: none)"; q "SELECT daemon_type, round(extract(epoch FROM timestamp - (SELECT at FROM began))) FROM daemon_heartbeats ORDER BY 1"
echo "ticks since"; q "SELECT status, count(*) FROM job_ticks WHERE timestamp > (SELECT at FROM began) GROUP BY 1"
[ "$started" = "$(docker inspect -f '{{.State.StartedAt}}' daemon)" ] && echo "the same process" || echo "ANOTHER PROCESS"
echo "log errors $(told 'Caught (an )?error|Failed to add heartbeat') retried_connections $(told 'Retrying failed database connection')"
echo "-- migrate"
docker run --rm --network bench "${settings[@]}" dagster:t sh -c 'dagster instance migrate 2>&1 | tail -25'
kill %1 2>/dev/null || true
