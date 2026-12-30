# Sourced by run.sh after the flow: 500 screens beside a web and a member service of production's size, and how much more
# they do when 50, 100 and 500 of their people type at once.
mkdir -m 777 "$RUN/many"
K6_ROOT="$(docker image inspect e2e-code-location:local --format '{{.Config.WorkingDir}}')"; export K6_ROOT
K6_ROOT="${K6_ROOT%/orchestration}"
many() { docker compose --progress quiet --project-name e2e --file "$here/compose.yml" --file "$RUN/health.json" --file "$here/many.compose.yml" "$@"; }
load="$platform/config/load-test.contract.json"
prefix="$(contract .identity.synthetic_members.load.username_prefix)"
GONGZZANG_LOAD="$(jq -cn --arg site "https://$WEB_HOST" --arg prefix "$prefix" \
  '{site: $site, members: [range(1; 31) | "\($prefix)\(.)"], password: env.PASSWORD, access: {client_id: "e2e", client_secret: "e2e"}}')"; export GONGZZANG_LOAD
steps='{"stages":[{"target":300,"duration":"60s"},{"target":300,"duration":"30s"},{"target":500,"duration":"60s"},{"target":500,"duration":"240s"}],"cut_at":285,
"typing":[{"rate":50,"startTime":"190s","duration":"40s"},{"rate":100,"startTime":"230s","duration":"40s"},{"rate":50,"startTime":"270s","duration":"80s"},{"rate":500,"startTime":"355s","duration":"30s"}],
"beside":{"executor":"constant-arrival-rate","rate":2,"timeUnit":"1s","duration":"390s","preAllocatedVUs":10,"maxVUs":20}}'
jq --argjson it "$steps" '.scenarios.gongzzang_stream_full += $it | .scenarios.gongzzang_stream_full.budget_requests = 1000000' "$load" >"$RUN/many/load.json"; chmod 644 "$RUN/many/load.json"
echo "== many: 500 screens and those who type, a web and a member service of 0.25 vCPU and 512 MB each"
many up --detach --wait --force-recreate --no-deps gongzzang-web member-api
# Each load member talks with another of them, and with one who has no screen open.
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
# Every second: the CPU each used so far (us), how long it was held back (us) and its own memory (bytes).
while sleep 1; do
  for name in gongzzang-web member-api db; do
    at="/sys/fs/cgroup/system.slice/docker-$(docker inspect --format '{{.Id}}' "e2e-$name-1").scope"
    echo "$(date +%s%3N) $name $(awk '/^(usage|throttled)_usec/ {printf "%s ", $2}' "$at/cpu.stat") $(awk '/^anon / {print $2}' "$at/memory.stat")"
  done
done >"$RUN/many/sizes.txt" 2>"$RUN/many/sizes.err" & sizes=$!
while sleep 20; do
  echo "db: $(many exec -T db psql -U "$DB_ADMIN" -d postgres -Atc "SELECT string_agg(usename || ' ' || n, ', ') FROM (SELECT usename, count(*) AS n FROM pg_stat_activity WHERE usename IS NOT NULL GROUP BY 1 ORDER BY 1) AS each" || true)" || true
done & connections=$!
many run --rm --no-deps member-steps k6 run --quiet --no-color --no-usage-report --no-thresholds -e SCENARIO=gongzzang_stream_full \
  -e "SUMMARY_PATH=/many/run.json" --out "csv=/many/run.csv" orchestration/load/services.js 2>&1 | grep -v 'request timeout' | tail -20 || true
kill "$sizes" "$connections" || true
wait "$talks" || true
docker logs e2e-gongzzang-web-1 2>&1 | grep -v '^W ' | tail -5 || true
docker logs e2e-member-api-1 2>&1 | grep -iE '"level":"(warn|error)"' | jq -r '.fields.message // .message' | sort | uniq -c | sort -rn | head -5 || true
sudo chmod -R a+rX "$RUN/many"
head -3 "$RUN/many/sizes.err" || true
node --max-old-space-size=8000 "$here/many-read.mjs" "$RUN/many"
