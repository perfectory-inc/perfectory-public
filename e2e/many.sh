# Sourced by run.sh after the flow: 500 screens on one web of production's size, its pauses beside its slow reads.
mkdir -m 777 "$RUN/many"
K6_ROOT="$(docker image inspect e2e-code-location:local --format '{{.Config.WorkingDir}}')"; export K6_ROOT
K6_ROOT="${K6_ROOT%/orchestration}"
many() { docker compose --progress quiet --project-name e2e --file "$here/compose.yml" --file "$RUN/health.json" --file "$here/many.compose.yml" "$@"; }
load="$platform/config/load-test.contract.json"
prefix="$(contract .identity.synthetic_members.load.username_prefix)"
GONGZZANG_LOAD="$(jq -cn --arg site "https://$WEB_HOST" --arg prefix "$prefix" \
  '{site: $site, members: [range(1; 31) | "\($prefix)\(.)"], password: env.PASSWORD, access: {client_id: "e2e", client_secret: "e2e"}}')"; export GONGZZANG_LOAD
scenario() { jq --argjson it "$1" '.scenarios.gongzzang_stream_full += $it | .scenarios.gongzzang_stream_full.budget_requests = 100000' "$load" >"$RUN/many/load.json"; chmod 644 "$RUN/many/load.json"; }
web() { WATCH_CPU="${3:-}" WEB_CPUS="$1" WEB_MEMORY="$2" many up --detach --wait --force-recreate --no-deps gongzzang-web; }
K6_SCRIPT="$platform/orchestration/load/services.js"; export K6_SCRIPT
screens() { WEB_CPUS=1 WEB_MEMORY=1g many run --rm member-steps k6 run --quiet --no-color --no-usage-report --no-thresholds -e SCENARIO=gongzzang_stream_full \
  -e "SUMMARY_PATH=/many/$1.json" --out "csv=/many/$1.csv" orchestration/load/services.js 2>&1 | grep -v 'request timeout' | tail -20; }
snapshot() { docker kill --signal USR2 e2e-gongzzang-web-1 >/dev/null; sleep "$1"; }

# The web when its screens hear past it: in the stream's place each asks the web for one small read, as it would for a pass.
node -e '
const { readFileSync, writeFileSync } = require("node:fs");
let s = readFileSync(process.argv[1], "utf8");
const put = (a, b) => { if (!s.includes(a)) throw new Error(a); s = s.replace(a, b); };
put("const [heard, ...reads] = http.batch([stream, ...asked]);", "const [heard, ...reads] = http.batch([request(gongzzang.site + flow.member_unread, headers, \"pass\"), ...asked]);\n  sleep(cut ? Math.max(0, left / 1000 - 0.5) : 290); heardTo = \"1\";");
writeFileSync(process.argv[2], s, { mode: 0o644 });
' "$K6_SCRIPT" "$RUN/many/apart.js"

steps='{"stages":[{"target":300,"duration":"60s"},{"target":300,"duration":"30s"},{"target":500,"duration":"60s"},{"target":500,"duration":"60s"},{"target":500,"duration":"90s"}],"cut_at":210,"beside":{"executor":"constant-arrival-rate","rate":2,"timeUnit":"1s","duration":"300s","preAllocatedVUs":10,"maxVUs":20}}'
for run in main apart; do
  echo "== many: 500 screens, a web of 0.25 vCPU and 512 MB, $run"
  scenario "$steps"
  web 0.25 512m "$run"
  [[ $run == main ]] || K6_SCRIPT="$RUN/many/apart.js"
  docker restart --time 1 e2e-member-api-1 >/dev/null; sleep 10
  while sleep 15; do echo "$run $(docker stats --no-stream --format '{{.Name}} {{.CPUPerc}} {{.MemUsage}}' e2e-member-api-1 e2e-gongzzang-web-1 e2e-edge-1 | tr '\n' ' ')"; done & sizes=$!
  screens "$run" || true
  kill "$sizes" || true
  docker kill --signal WINCH e2e-gongzzang-web-1 >/dev/null; sleep 25
  docker logs e2e-gongzzang-web-1 2>&1 | grep '^W ' >"$RUN/many/$run.log" || true
  docker stats --no-stream --format '{{.Name}} {{.CPUPerc}} {{.MemUsage}}' | grep -E 'web|member'
done
K6_SCRIPT="$platform/orchestration/load/services.js"
echo "== many: what 500 screens hold"
scenario '{"stages":[{"target":500,"duration":"40s"},{"target":500,"duration":"110s"}],"cut_at":0,"beside":{"executor":"constant-arrival-rate","rate":2,"timeUnit":"1s","duration":"150s","preAllocatedVUs":10,"maxVUs":20}}'
web 2 3g
screens warm >/dev/null 2>&1 & warming=$!
wait "$warming" || true
sleep 20; snapshot 15
screens held & held=$!
for _ in $(seq 120); do
  open="$(docker logs --tail 5 e2e-gongzzang-web-1 2>&1 | sed -n 's/^W .*"sockets":\([0-9]*\).*/\1/p' | tail -1)"
  ((${open:-0} < 1000)) || break
  sleep 2
done
echo "sockets: $open"; sleep 40; snapshot 20
wait "$held" || true
docker logs e2e-gongzzang-web-1 2>&1 | grep '^W ' >"$RUN/many/held.log" || true
sudo chmod -R a+rX "$RUN/many"
node --max-old-space-size=8000 "$here/many-read.mjs" "$RUN/many"
