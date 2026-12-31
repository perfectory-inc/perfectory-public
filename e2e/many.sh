# Sourced by run.sh after the flow: 500 screens beside webs and a member service of production's size, while 200, 300 and
# 500 of their people type at once: one web and two, passing every typing on and dropping it first.
mkdir -m 777 "$RUN/many"
K6_ROOT="$(docker image inspect e2e-code-location:local --format '{{.Config.WorkingDir}}')"; export K6_ROOT
K6_ROOT="${K6_ROOT%/orchestration}"
many() { docker compose --progress quiet --project-name e2e --file "$here/compose.yml" --file "$RUN/health.json" --file "$here/many.compose.yml" "$@"; }
load="$platform/config/load-test.contract.json"
prefix="$(contract .identity.synthetic_members.load.username_prefix)"
GONGZZANG_LOAD="$(jq -cn --arg site "https://$WEB_HOST" --arg prefix "$prefix" \
  '{site: $site, members: [range(1; 31) | "\($prefix)\(.)"], password: env.PASSWORD, access: {client_id: "e2e", client_secret: "e2e"}}')"; export GONGZZANG_LOAD
steps='{"stages":[{"target":500,"duration":"60s"},{"target":500,"duration":"140s"}],"cut_at":0,
"typing":[{"rate":200,"startTime":"80s","duration":"30s"},{"rate":300,"startTime":"120s","duration":"30s"},{"rate":500,"startTime":"160s","duration":"30s"}],
"saying":{"executor":"constant-arrival-rate","rate":1,"timeUnit":"1s","startTime":"65s","duration":"130s","preAllocatedVUs":5,"maxVUs":30},
"beside":{"executor":"constant-arrival-rate","rate":2,"timeUnit":"1s","duration":"200s","preAllocatedVUs":10,"maxVUs":40}}'
jq --argjson it "$steps" '.scenarios.gongzzang_stream_full += $it | .scenarios.gongzzang_stream_full.budget_requests = 1000000' "$load" >"$RUN/many/load.json"; chmod 644 "$RUN/many/load.json"
# Each load member talks with another of them, and with one who has no screen open.
export WEB_KEEPS="" WEB_TYPING=100000
(
  store() { many exec -T db psql --no-psqlrc --set ON_ERROR_STOP=1 -At -U "$DB_ADMIN" -d foundation "$@"; }
  until [[ "$(store -c "SELECT count(*) FROM member.synthetic_member WHERE kind = 'load'")" == 30 ]]; do sleep 1; done
  store <<'SQL'
WITH one AS (SELECT member_id, row_number() OVER (ORDER BY member_id) AS nth FROM member.synthetic_member WHERE kind = 'load'),
     quiet AS (SELECT member_id FROM member.acting_member JOIN member.gongzzang_import USING (member_id) LIMIT 1),
     pair AS (SELECT 'aaaaaaaa' AS head, a.member_id AS seeker, b.member_id AS holder FROM one a JOIN one b ON b.nth = a.nth + 15
              UNION ALL SELECT 'bbbbbbbb', one.member_id, quiet.member_id FROM one, quiet)
INSERT INTO member.conversation (conversation_id, listing_id, seeker_member_id, holder_member_id)
SELECT (head || substr(gen_random_uuid()::text, 9))::uuid, (SELECT listing_id FROM listing.listing LIMIT 1), seeker, holder FROM pair;
INSERT INTO member.alias (member_id, name) SELECT member_id, '합성 회원' FROM member.member
 WHERE member_id IN (SELECT unnest(ARRAY[seeker_member_id, holder_member_id]) FROM member.conversation) ON CONFLICT DO NOTHING;
SELECT 'talks made: ' || count(*) || ', open ' || count(*) FILTER (WHERE state = 'open') FROM member.conversation_state WHERE conversation_id::text ~ '^(aaaaaaaa|bbbbbbbb)';
SQL
) & talks=$!
# <name> <webs> <how long a web keeps a quiet connection, or nothing for Node's own> <how many typings a web passes on at once>
for each in "one-as-now 1 - 100000" "one-drops 1 125000 5" "two-as-now 2 125000 100000" "two-drops 2 125000 5"; do
  read -r run webs keeps drops <<<"$each"
  export WEB_KEEPS="${keeps/-/}" WEB_TYPING="$drops"
  echo "== many: $run"
  many up --detach --wait --force-recreate --no-deps --scale "gongzzang-web=$webs" gongzzang-web member-api
  names="member-api-1 db-1"; for nth in $(seq "$webs"); do names+=" gongzzang-web-$nth"; done
  # Every second: the CPU each used so far (us), how long it was held back (us) and its own memory (bytes).
  while sleep 1; do
    for name in $names; do
      at="/sys/fs/cgroup/system.slice/docker-$(docker inspect --format '{{.Id}}' "e2e-$name").scope"
      echo "$(date +%s%3N) $name $(awk '/^(usage|throttled)_usec/ {printf "%s ", $2}' "$at/cpu.stat") $(awk '/^anon / {print $2}' "$at/memory.stat")"
    done
  done >"$RUN/many/$run.sizes" 2>"$RUN/many/$run.err" & sizes=$!
  since="$(date --utc +%Y-%m-%dT%H:%M:%SZ)"
  many run --rm --no-deps member-steps k6 run --quiet --no-color --no-usage-report --no-thresholds -e SCENARIO=gongzzang_stream_full \
    -e "SUMMARY_PATH=/many/$run.json" --out "csv=/many/$run.csv" orchestration/load/services.js 2>&1 | grep -v 'request timeout' | tail -5 || true
  kill "$sizes" || true
  for nth in $(seq "$webs"); do docker logs "e2e-gongzzang-web-$nth" 2>&1 | grep -vE 'Next.js|Local:|Network:|Ready|Running next' | sort | uniq -c | sort -rn | cut -c1-400 | head -8 || true; done
  echo "the front door's own errors:"; docker logs --since "$since" e2e-edge-1 2>&1 | grep '"level":"error"' | jq -r '"\(.request.method // "") \(.request.uri // "" | gsub("[0-9a-f-]{36}"; "ID")) \(.status // "") \(.msg | gsub("[0-9.]+:[0-9]+"; "at"))"' | sort | uniq -c | sort -rn | head -8 || true
done
wait "$talks" || true
docker logs e2e-member-api-1 2>&1 | grep -iE '"level":"(warn|error)"' | cut -c1-300 | sort | uniq -c | sort -rn | head -5 || true
sudo chmod -R a+rX "$RUN/many"
node --max-old-space-size=8000 "$here/many-read.mjs" "$RUN/many" one-as-now one-drops two-as-now two-drops
