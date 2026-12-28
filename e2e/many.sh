# Sourced by run.sh after the flow: 500 screens whose news comes from the member service itself, on one of production's
# size and then on two, beside a web of production's size.
mkdir -m 777 "$RUN/many"
K6_ROOT="$(docker image inspect e2e-code-location:local --format '{{.Config.WorkingDir}}')"; export K6_ROOT
K6_ROOT="${K6_ROOT%/orchestration}"
many() { docker compose --progress quiet --project-name e2e --file "$here/compose.yml" --file "$RUN/health.json" --file "$here/many.compose.yml" "$@"; }
load="$platform/config/load-test.contract.json"
prefix="$(contract .identity.synthetic_members.load.username_prefix)"
GONGZZANG_LOAD="$(jq -cn --arg site "https://$WEB_HOST" --arg prefix "$prefix" \
  '{site: $site, members: [range(1; 31) | "\($prefix)\(.)"], password: env.PASSWORD, access: {client_id: "e2e", client_secret: "e2e"}}')"; export GONGZZANG_LOAD
steps='{"stages":[{"target":300,"duration":"60s"},{"target":300,"duration":"30s"},{"target":500,"duration":"60s"},{"target":500,"duration":"60s"},{"target":500,"duration":"90s"}],"cut_at":210,"beside":{"executor":"constant-arrival-rate","rate":2,"timeUnit":"1s","duration":"300s","preAllocatedVUs":10,"maxVUs":20}}'
jq --argjson it "$steps" '.scenarios.gongzzang_stream_full += $it | .scenarios.gongzzang_stream_full.budget_requests = 100000' "$load" >"$RUN/many/load.json"; chmod 644 "$RUN/many/load.json"
for servers in 1 2; do
  run="servers-$servers"
  echo "== many: 500 screens, a web and $servers member service(s) of 0.25 vCPU and 512 MB each"
  many up --detach --wait --force-recreate --no-deps --scale "member-api=$servers" gongzzang-web member-api
  sleep 10
  while sleep 15; do
    echo "$run $(docker stats --no-stream --format '{{.Name}} {{.CPUPerc}} {{.MemUsage}}' | grep -E 'web|member|edge' | tr '\n' ' ') db: $(many exec -T db psql -U "$DB_ADMIN" -d postgres -Atc "SELECT string_agg(usename || ' ' || n, ', ') FROM (SELECT usename, count(*) AS n FROM pg_stat_activity WHERE usename IS NOT NULL GROUP BY 1 ORDER BY 1) AS each" || true)" || true
  done & sizes=$!
  many run --rm --no-deps member-steps k6 run --quiet --no-color --no-usage-report --no-thresholds -e SCENARIO=gongzzang_stream_full \
    -e "SUMMARY_PATH=/many/$run.json" --out "csv=/many/$run.csv" orchestration/load/services.js 2>&1 | grep -v 'request timeout' | tail -20 || true
  kill "$sizes" || true
  docker logs e2e-gongzzang-web-1 2>&1 | grep '^W ' >"$RUN/many/$run.log" || true
  for each in $(seq "$servers"); do docker logs "e2e-member-api-$each" 2>&1 | grep -iE '"level":"(warn|error)"| WARN | ERROR ' | sort | uniq -c | sort -rn | head -5 || true; done
done
sudo chmod -R a+rX "$RUN/many"
node --max-old-space-size=8000 "$here/many-read.mjs" "$RUN/many"
