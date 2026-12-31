#!/usr/bin/env bash
# One member's way through the images a release ships: sign in, list with a photo, staff approve, the public sees it.
# Then the way of each lane of lanes/ through them (lanes/run.py). Not beside it: a container that starts changes the
# host's network, and Chrome drops the requests it has open (ERR_NETWORK_CHANGED).
#   e2e/run.sh <images.json>     name -> image reference of runtime, code-location, identity, identity-config, console,
#                                gongzzang-web, matching and documents (scripts/deploy/aws-images-build.py writes it)
# Every setting's value comes from the contract AWS runs on. Leaves the stack up when a step fails, for its logs.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"; root="$(dirname "$here")"
platform="$root/platforms/foundation-platform"; identity="$root/platforms/identity-platform"; aws="$platform/infra/aws"; base="$platform/infra/aws-base"
contract() { jq -er "$1" "$platform/config/aws-platform.contract.json"; }
image() { jq -er --arg name "$1" '.[$name]' "$images"; }
pinned() { jq -er --arg ref "$1" '.container_images[$ref] | "\($ref)@\(.)"' "$root/tools/technology-versions.contract.json"; }
images="$1"
tries=0

RUN="$(mktemp -d)"; export RUN
mkdir -m 777 "$RUN/tokens" "$RUN/results"; mkdir -m 755 "$RUN/tax"
SECRET="$(openssl rand -hex 16)"; export SECRET
PASSWORD="E2e-$(openssl rand -hex 12)!"; export PASSWORD STAFF_LOGIN=staff@example.test
LONG_SECRET="$SECRET$SECRET"; export LONG_SECRET
OLD_PASSWORD="old $(openssl rand -hex 8)!"; export OLD_PASSWORD OLD_LOGIN=old.member@example.test OLD_UNCONFIRMED=old.unconfirmed@example.test
# compose.yml's names for the images: what the release ships, and the ones it takes as they are, by the digest AWS runs.
name_image() {
  [[ "$2" != *@* ]] || bash "$root/scripts/ci/docker-pull.sh" "$2"
  docker tag "$2" "e2e-$1:local"
}
for name in runtime code-location identity identity-config console gongzzang-web; do
  reference="$(image "$name")"
  name_image "$name" "$reference"
done
for name in zitadel zitadel-login; do
  mirrored="$(contract ".images.mirrors[] | select(contains(\"/$name:\"))")"
  reference="$(pinned "$mirrored")"
  name_image "$name" "$reference"
done
# What only the sign-in's configuration makes, until it has.
export LOGIN_TOKEN=none MEMBER_IMPORT_TOKEN=none MEMBER_LINK_TOKEN=none SIGN_IN_TOKEN=none CONSOLE_CLIENT_SECRET=none STAFF_RIGHTS=none
REGION="$(contract .region)"
MEMBER_KEYS_BUCKET="$(contract .member_api.contact_keys.bucket)"
MEMBER_PAPERS_BUCKET="$(contract .member_api.papers.bucket)"
WORK_BUCKET="$(contract .collect.work_store.bucket)"
API_HOST="$(contract .api_edge.hostname)"
CONSOLE_HOST="$(contract '.staff.public_base_url | ltrimstr("https://")')"
DB_ADMIN="$(contract .database.master_username)"
GONGZZANG_DB="$(contract .database.gongzzang_app.name)"
ISSUER_HOST="$(jq -er .public_issuer.host "$identity/config/identity-runtime-endpoints.contract.json")"
WEB_HOST="$(jq -er '.applications[0].login_base_uri | ltrimstr("https://")' "$identity/config/member-applications.v1.json")"
export REGION MEMBER_KEYS_BUCKET MEMBER_PAPERS_BUCKET WORK_BUCKET API_HOST CONSOLE_HOST DB_ADMIN GONGZZANG_DB ISSUER_HOST WEB_HOST
INQUIRY_ADDRESS="$(contract .member_api.inquiry.address)"; export INQUIRY_ADDRESS
export R2_BUCKET=e2e-photos LEDGER_BUCKET=e2e-ledger CONTACT_KEY LOOKUP_KEY
CONTACT_KEY="$(contract .member_api.keys.contact)"
LOOKUP_KEY="$(contract .member_api.keys.lookup)"

# The browsers come while the stack starts.
(cd "$here" && pnpm install --frozen-lockfile && pnpm exec playwright install --with-deps chromium webkit) >"$RUN/browsers.log" 2>&1 &
browsers=$!

# Each service is up when the command AWS asks it with says so.
jq '.ecs.health_checks | . + {"identity-api-2": ."identity-api", "foundation-api-2": ."foundation-api", "console-2": .console}
  | {services: map_values({healthcheck: {test: ., interval: "3s", timeout: "5s", retries: 60}})}' \
  "$platform/config/aws-platform.contract.json" >"$RUN/health.json"
compose() { docker compose --progress quiet --project-name e2e --file "$here/compose.yml" --file "$RUN/health.json" "$@"; }
once() { compose run --rm "$@"; }
# sql <login> <database> <psql flags...>: the statements on stdin, in the database container, which holds the passwords.
sql() { compose exec -T db psql --no-psqlrc --quiet --set ON_ERROR_STOP=1 -U "$1" -d "$2" "${@:3}" >/dev/null; }

echo "== certificates"
names="DNS:$ISSUER_HOST,DNS:$API_HOST,DNS:$WEB_HOST,DNS:$CONSOLE_HOST,DNS:*.r2.cloudflarestorage.com,DNS:*.e2e.r2.cloudflarestorage.com,DNS:api.cloudflare.com,DNS:api.odcloud.kr"
names+=",DNS:*.$REGION.amazonaws.com,DNS:*.s3.$REGION.amazonaws.com"
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=e2e -addext keyUsage=critical,keyCertSign -keyout "$RUN/ca.key" -out "$RUN/ca.pem" 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj /CN=edge -keyout "$RUN/edge.key" -out "$RUN/edge.csr" 2>/dev/null
openssl x509 -req -in "$RUN/edge.csr" -CA "$RUN/ca.pem" -CAkey "$RUN/ca.key" -CAcreateserial -days 2 \
  -extfile <(printf 'subjectAltName=%s\nauthorityKeyIdentifier=keyid' "$names") -out "$RUN/edge.pem" 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj /CN=db -keyout "$RUN/db.key" -out "$RUN/db.csr" 2>/dev/null
openssl x509 -req -in "$RUN/db.csr" -CA "$RUN/ca.pem" -CAkey "$RUN/ca.key" -CAcreateserial -days 2 \
  -extfile <(printf 'subjectAltName=DNS:db\nauthorityKeyIdentifier=keyid') -out "$RUN/db.pem" 2>/dev/null
chmod 644 "$RUN"/*.pem "$RUN/edge.key"; chmod 755 "$RUN"

# What the tax office says of the one business: its status code, none for a number it does not know.
tax_office_says() { printf %s "$1" >"$RUN/tax/code"; }
tax_office_says 01
printf '\240' >"$RUN/tax/no-words" # an empty CBOR map: what Textract reads (Caddyfile)

# Which stored passwords the login server opens, and what it makes of one, as it runs on AWS.
sed -n 's/^ *{ name = "\(ZITADEL_SYSTEMDEFAULTS_PASSWORDHASHER_[A-Z0-9_]*\)", value = "\([^"]*\)" },$/\1=\2/p' "$aws/identity.tf" >"$RUN/hasher.env"

echo "== databases"
# Every login's password, under the names the bootstraps read.
cat "$base"/{foundation,identity}-bootstrap.sql "$aws/gongzzang-bootstrap.sql" | sed -n 's/^\\getenv [a-z_]* \([A-Z_]*\)$/\1/p' | sort -u |
  sed "s/\$/=$SECRET/" >"$RUN/passwords.env"
bash "$root/scripts/ci/docker-pull.sh" --compose --project-name e2e --file "$here/compose.yml" --profile once
until compose build db; do ((++tries < 4)); sleep 10; done  # its packages come from the network
compose up --detach --wait db
compose up --detach aws edge
cat "$base"/{role-password,foundation-bootstrap}.sql "$root/packages/web-session/session.sql" | sql "$DB_ADMIN" postgres --set db_name=foundation
cat "$base"/{role-password,identity-bootstrap}.sql | sql "$DB_ADMIN" postgres
cat "$base/role-password.sql" "$aws/gongzzang-bootstrap.sql" | sql "$DB_ADMIN" postgres --set db_name="$GONGZZANG_DB"

# The migrate tasks' steps, in their order. Twice: a release runs them over what the last one left.
for _ in 1 2; do
  sql "$DB_ADMIN" foundation <"$base/foundation-migrate-open.sql"
  once foundation-migrate
  cat "$platform/infra/compose/grant-foundation-runtime.sql" "$base/foundation-runtime-grants-aws.sql" | sql foundation_migrator foundation
  sql "$DB_ADMIN" foundation <"$platform/infra/compose/finalize-foundation.sql"

  cat "$aws/identity-migrate-open.sql" "$identity/infra/compose/normalize-identity-database-acl.sql" | sql "$DB_ADMIN" identity
  once identity-migrate
  sql identity_migrator identity --set identity_api_role=identity_api \
    --set identity_provisioner_role=identity_provisioner <"$identity/infra/compose/grant-identity-runtime-access.sql"
  sql "$DB_ADMIN" identity <"$identity/infra/compose/finalize-identity.sql"

  sql "$DB_ADMIN" "$GONGZZANG_DB" <<<'GRANT USAGE, CREATE ON SCHEMA public TO gongzzang_migrator;'
  cat "$root/packages/web-session/session.sql" "$root/products/gongzzang/apps/web/db/limits.sql" "$aws/gongzzang-grants-aws.sql" | sql gongzzang_migrator "$GONGZZANG_DB"
done
for database in foundation identity; do sql "$DB_ADMIN" "$database" <"$here/roles.sql"; done

echo "== AWS stand-ins"
compose exec -T aws python - <<PY
import boto3
at = {"endpoint_url": "http://127.0.0.1:5000", "region_name": "$REGION", "aws_access_key_id": "e2e", "aws_secret_access_key": "e2e"}
for bucket in ("$MEMBER_KEYS_BUCKET", "$MEMBER_PAPERS_BUCKET", "$LEDGER_BUCKET", "$WORK_BUCKET", "$R2_BUCKET"):
    boto3.client("s3", **at).create_bucket(Bucket=bucket, CreateBucketConfiguration={"LocationConstraint": "$REGION"})
# The gateway reads the photo store by its binding, not by a signed request.
boto3.client("s3", **at).put_bucket_policy(Bucket="$R2_BUCKET", Policy='{"Version":"2012-10-17","Statement":[{"Effect":"Allow","Principal":"*","Action":"s3:GetObject","Resource":"arn:aws:s3:::$R2_BUCKET/*"}]}')
kms = boto3.client("kms", **at)
for alias, spec, usage in (("$CONTACT_KEY", "SYMMETRIC_DEFAULT", "ENCRYPT_DECRYPT"), ("$LOOKUP_KEY", "HMAC_256", "GENERATE_VERIFY_MAC")):
    kms.create_alias(AliasName=alias, TargetKeyId=kms.create_key(KeySpec=spec, KeyUsage=usage)["KeyMetadata"]["KeyId"])
PY

echo "== sign-in"
once zitadel-init
once zitadel-setup
sudo chmod -R a+r "$RUN/tokens"
LOGIN_TOKEN="$(tr -d '\n' <"$RUN/tokens/login")"; export LOGIN_TOKEN
compose up --detach --wait zitadel
config="$identity/config"
export TF_VAR_zitadel_host=zitadel TF_VAR_zitadel_port=8080 TF_VAR_issuer_host="$ISSUER_HOST" \
  PG_CONN_STR="postgres://zitadel_config:$SECRET@db:5432/zitadel_config?sslmode=verify-full&sslrootcert=/e2e/ca.pem" \
  TF_VAR_state_passphrase="$SECRET" TF_VAR_smtp_user=e2e TF_VAR_smtp_password=e2e TF_VAR_member_idps='{}' TF_VAR_recoveries='[]' TF_VAR_sign_outs='[]' \
  TF_VAR_staff_owner="{\"email\":\"$STAFF_LOGIN\"}" \
  TF_VAR_load_members_credentials="{\"password\":\"$PASSWORD\"}" TF_VAR_owner_trial_credentials="{\"password\":\"$PASSWORD\"}"
TF_VAR_admin_token="$(tr -d '\n' <"$RUN/tokens/admin")"
# Read below by their prefix.
# shellcheck disable=SC2034
{
  TF_VAR_org_name="$(contract .identity.zitadel.org)"
  TF_VAR_project_name="$(contract .identity.zitadel.project)"
  TF_VAR_owner_username="$(contract .identity.zitadel.owner_username)"
  TF_VAR_member_org_name="$(contract .identity.zitadel.member_org)"
  TF_VAR_member_project_name="$(contract .identity.zitadel.member_project)"
  TF_VAR_member_link="$(contract '.identity.zitadel | {username: .member_link_username} | tojson')"
  # The machine users' tokens of a period far ahead, as setup's own above.
  TF_VAR_tokens='{"period":12594,"months":2}'
  TF_VAR_administrators="$(contract '.identity.zitadel | {org: .admin_org, configuration: .configuration_username, login_pages: .login_pages_username} | tojson')"
  TF_VAR_member_import="$(contract '.member_import.active | tostring')"
  TF_VAR_access="$(contract '.staff.access | tojson')"
  TF_VAR_smtp="$(contract '.identity.smtp | tojson')"
  TF_VAR_load_test="$(contract '.identity.load_test | tojson')"
  TF_VAR_audiences="$(contract '.identity.audiences | tojson')"
  TF_VAR_synthetic_members="$(contract '.identity.synthetic_members | tojson')"
  TF_VAR_console_applications="$(<"$config/staff-console-applications.v1.json")"
  TF_VAR_member_applications="$(<"$config/member-applications.v1.json")"
  # The one staff member of this stack verifies offices too, which production's was given at the console.
  TF_VAR_staff_grants="$(jq '.grants += [{who: "owner", role: "BrokerVerifier"}]' "$config/staff-grants.v1.json")"
  TF_VAR_login_policy="$(<"$config/staff-login-policy.v1.json")"
  TF_VAR_member_login_policy="$(<"$config/member-login-policy.v1.json")"
  TF_VAR_principal_policy="$(<"$config/workload-principal-policy.v1.json")"
  TF_VAR_principal_kind_action="$(<"$identity/infra/zitadel/actions/principal-kind.js")"
}
passed=(--env PG_CONN_STR)
for name in $(compgen -v TF_VAR_); do export "${name?}"; passed+=(--env "$name"); done
once "${passed[@]}" identity-config
sudo chmod -R a+r "$RUN/results"
result() { jq -er ".$1" "$RUN/results/results.json"; }
link() { jq -er ".$1" "$RUN/results/member_link.json"; }
PROJECT_ID="$(result project_id)"
OWNER_SUBJECT="$(result owner_subject)"
STAFF_ORG_ID="$(result staff_org_id)"
MEMBER_ORG_ID="$(result member_org_id)"
MEMBER_API_AUDIENCE="$(result member_api_audience)"
LISTING_API_AUDIENCE="$(result listing_api_audience)"
GONGZZANG_AUDIENCE="$(result gongzzang_app_audience)"
CONSOLE_CLIENT_ID="$(result dawneer_client_id)"
CONSOLE_CLIENT_SECRET="$(result dawneer_client_secret)"
GONGZZANG_CLIENT_ID="$(result gongzzang_client_id)"
MEMBER_LINK_TOKEN="$(link token)"
MEMBER_IMPORT_TOKEN="$(jq -er .token "$RUN/results/member_import.json")"
SIGN_IN_TOKEN="$(link sign_in_token)"
SIGN_IN_CLIENTS="$(link sign_in_clients)"
SYNTHETIC="$(link synthetic)"
STAFF_RIGHTS="$(<"$RUN/results/staff_rights.json")"
export PROJECT_ID OWNER_SUBJECT STAFF_ORG_ID MEMBER_ORG_ID MEMBER_API_AUDIENCE LISTING_API_AUDIENCE GONGZZANG_AUDIENCE \
  CONSOLE_CLIENT_ID CONSOLE_CLIENT_SECRET GONGZZANG_CLIENT_ID MEMBER_IMPORT_TOKEN MEMBER_LINK_TOKEN SIGN_IN_TOKEN SIGN_IN_CLIENTS SYNTHETIC STAFF_RIGHTS

echo "== services"
MEMBER_LOGIN="$(contract .identity.synthetic_members.load.username_prefix)1"; export MEMBER_LOGIN
at() { curl --silent --show-error --fail --cacert "$RUN/ca.pem" --resolve "$1:443:127.0.0.1" --max-time 10 "${@:3}" "https://$1$2"; }
subject="$(at "$ISSUER_HOST" /v2/users --header "Authorization: Bearer $TF_VAR_admin_token" --json \
  "{\"queries\":[{\"userNameQuery\":{\"userName\":\"$MEMBER_LOGIN\"}}]}" | jq -er '.result | if length == 1 then .[0].userId else error end')"
uploads() { jq -er ".[\"x-listing\"].photo_upload.$1" "$platform/config/listing.contract.json"; }
PHOTO_MAX_BYTES="$(uploads max_bytes)"
PHOTOS_A_DAY="$(uploads per_member_per_day)"
export PHOTO_MAX_BYTES PHOTOS_A_DAY
sql "$DB_ADMIN" foundation --set subject="$subject" --set photos_a_day="$PHOTOS_A_DAY" <"$here/seed.sql"
compose up --detach --wait login {identity-api,foundation-api,console}{,-2} member-api listing-api gongzzang-web
while read -r host path; do
  at "$host" "$path" --output /dev/null --retry 30 --retry-delay 2 --retry-all-errors
  echo "up: https://$host$path"
done <<EOF
$ISSUER_HOST /.well-known/openid-configuration
$ISSUER_HOST /ui/v2/login/ready
$API_HOST /v1/terms
$API_HOST /v1/listings
$WEB_HOST /login
$CONSOLE_HOST /
EOF

echo "== nothing of the site is for a search engine until launch"
# The site's host is gongzzang.com from then on, and this goes. A redirect, a missing page and a file say it as well.
script="$(at "$WEB_HOST" /login | grep -o '/_next/static/[^"]*\.js' | sed -n 1p)"
for path in / /login /login/none /me /none /robots.txt /opengraph-image.png /api/platform/none "$script" /_next/static/none.js; do
  at "$WEB_HOST" "$path" --no-fail --output /dev/null --dump-header - | grep -i '^x-robots-tag: noindex' >/dev/null ||
    { echo "$path may be indexed" >&2; exit 1; }
done

echo "== an old member"
# The old service's tables, every column its contract names, and the old login server's as the import reads them: two
# members, one of whom never confirmed their e-mail, their password kept as Keycloak keeps one.
for database in old_service old_logins; do sql "$DB_ADMIN" postgres <<<"CREATE DATABASE $database"; done
{
  echo 'CREATE SCHEMA gz_core;'
  jq -r '.tables | to_entries[] | "CREATE TABLE \(.key) (\([.value.mapped[], .value.dropped[] | . + (
    if test("(^|_)id$") then " uuid" elif test("_at$") then " timestamptz" elif test("^active$|_verified$") then " boolean"
    elif . == "version" then " integer" else " text" end)] | join(", ")));"' "$platform/config/gongzzang-member-import.contract.json"
  cat "$here/old-member.sql"
} | sql "$DB_ADMIN" old_service --set login="$OLD_LOGIN" --set unconfirmed="$OLD_UNCONFIRMED"
compose exec -T --env OLD_PASSWORD gongzzang-web node - <<'JS' | sql "$DB_ADMIN" old_logins --set login="$OLD_LOGIN" --set unconfirmed="$OLD_UNCONFIRMED"
const { argon2Sync, randomBytes } = require("node:crypto");
const nonce = randomBytes(16);
const argon2id = { message: process.env.OLD_PASSWORD, nonce, parallelism: 1, tagLength: 32, memory: 7168, passes: 5 };
const cost = { hashIterations: 5, algorithm: "argon2", additionalParameters:
  { hashLength: ["32"], memory: ["7168"], type: ["id"], version: ["1.3"], parallelism: ["1"] } };
const secret = { value: argon2Sync("argon2id", argon2id).toString("base64"), salt: nonce.toString("base64"), additionalParameters: {} };
console.log(`CREATE TABLE realm (id varchar(36), name varchar(255));
CREATE TABLE user_entity (id varchar(36), realm_id varchar(255), username varchar(255), email varchar(255),
                          email_verified boolean, enabled boolean);
CREATE TABLE credential (user_id varchar(36), type varchar(255), credential_data text, secret_data text);
CREATE TABLE federated_identity (user_id varchar(36), identity_provider varchar(255));
INSERT INTO realm VALUES ('members', 'gongzzang-platform');
INSERT INTO user_entity VALUES ('00000000-0000-4000-8000-000000000001', 'members', :'login', :'login', true, true),
    ('00000000-0000-4000-8000-000000000002', 'members', :'unconfirmed', :'unconfirmed', false, true);
INSERT INTO credential SELECT id, 'password', '${JSON.stringify(cost)}',
                              '${JSON.stringify(secret)}' FROM user_entity;`);
JS
once member-import | jq -e 'if .imported == 2 and .passwords == 2 then . else error end'
# What the login server holds of the two members, by the numbers the member store gave them: how each one's password is
# kept now (its way alone is read, never the rest), and that nothing it was ever told names a person.
old_members() { compose exec -T db psql --no-psqlrc --set ON_ERROR_STOP=1 -At -U "$DB_ADMIN" "$@"; }
OLD_NUMBERS="$(old_members -d foundation -c "SELECT string_agg(zitadel_sub, ',') FROM member.member JOIN member.gongzzang_import USING (member_id)")"
kept_as() {
  local ways named
  ways="$(old_members -d zitadel --set numbers="$OLD_NUMBERS" <<'SQL'
SELECT string_agg(way, ' ') FROM (
  SELECT DISTINCT ON (aggregate_id) concat_ws(' ', split_part(payload ->> 'encodedHash', '$', 2), split_part(payload ->> 'encodedHash', '$', 4)) AS way
  FROM eventstore.events2
  WHERE aggregate_type = 'user' AND payload ->> 'encodedHash' <> '' AND aggregate_id = ANY (string_to_array(:'numbers', ','))
  ORDER BY aggregate_id, sequence DESC) newest;
SQL
  )"
  named="$(old_members -d zitadel <<<"SELECT count(*) FROM eventstore.events2 WHERE payload::text ~ 'old\.(member|unconfirmed)|길동|길순|synthetic-ci|010-?0000-?000|00000000-0000-4000-8000'")"
  echo "events of the login server that name an old member: $named"
  [[ "$named" == 0 ]]
  echo "the old members' passwords are kept as: $ways"
  [[ "$ways" == "$1 $1" ]]
}
kept_as "argon2id m=7168,t=5,p=1"
# The floor on imported passwords goes back after the last import: one who signs in for the first time then still gets in.
grep ARGON2_MINMEMORY "$RUN/hasher.env"; sed -i /ARGON2_MINMEMORY/d "$RUN/hasher.env"
compose up --detach --wait zitadel
settings=$(compose ps --quiet zitadel | xargs docker inspect --format '{{json .Config.Env}}')
[[ "$settings" == *PASSWORDHASHER* && "$settings" != *ARGON2_MINMEMORY* ]]

echo "== the flow"
wait "$browsers" || { cat "$RUN/browsers.log"; exit 1; }
# The browsers find the stack by the public names, as `edge` answers to them.
EDGE_NAMES="$(compose config --format json | jq -er '.services.edge.networks.default.aliases | join(",")')"; export EDGE_NAMES
sudo tee --append /etc/hosts >/dev/null <<<"127.0.0.1 ${EDGE_NAMES//,/ }"
(cd "$here" && pnpm test)
# Each copy answered a part of it.
copies="$(compose ps --quiet member-api listing-api)"
mapfile -t copies <<<"$copies"
[[ ${#copies[@]} == 4 ]]
for copy in "${copies[@]}"; do
  docker logs "$copy" >"$RUN/copy.log" 2>&1
  answered="$(grep -c '"route":"/v1/' "$RUN/copy.log")"
  echo "a copy answered $answered requests"
done
echo "== a deploy's last look"
# The two terms every member consents to, published as an approval in the console publishes them.
sql "$DB_ADMIN" foundation <<'SQL'
INSERT INTO member.consent_terms_draft (draft_id, revision, terms_id, kind, effective_from, body, written_by)
SELECT gen_random_uuid(), 1, replace(kind, '_', '-') || '-e2e', kind, current_date,
       jsonb_build_object('terms_id', replace(kind, '_', '-') || '-e2e', 'kind', kind, 'effective_from', to_char(current_date, 'YYYY-MM-DD'),
                          'title', '합성 약관', 'major', true, 'body', '합성 전문', 'recipients', '[]'::jsonb,
                          'refusal_right', '', 'refusal_consequence', ''), 'e2e'
FROM unnest(ARRAY['terms_of_service', 'privacy_policy']) kind;
INSERT INTO member.consent_terms_decision (draft_id, revision, decision, decided_by)
SELECT draft_id, revision, 'approved', 'e2e' FROM member.consent_terms_draft WHERE written_by = 'e2e';
INSERT INTO member.consent_terms (terms_id, kind, effective_from, body)
SELECT terms_id, kind, effective_from, body FROM member.consent_terms_draft WHERE written_by = 'e2e';
SQL
# Another load member than the browsers': the member service makes one at its first look.
GONGZZANG_LOAD="$(jq -cn --arg site "https://$WEB_HOST" --arg member "${MEMBER_LOGIN%1}2" \
  '{site: $site, members: [$member], password: env.PASSWORD, access: {client_id: "e2e", client_secret: "e2e"}}')"; export GONGZZANG_LOAD
once member-steps | jq -e '.metrics.step_ok.values.rate == 1'
echo "== staff rights"
# Every change has its two rows and none failed, and no link's code is in a row or a log.
staff_rows="$(old_members -d identity <<'SQL'
SELECT string_agg(format('%s %s %s', action, result, rows), E'\n' ORDER BY action, result) FROM (
  SELECT action, result, count(*) AS rows FROM identity.audit_event WHERE object_type = 'staff_account' GROUP BY 1, 2) told;
SQL
)"
echo "$staff_rows"
for change in 'invite %s 3' 'roles %s 1' 'name %s 2' 'password_link %s 1' 'deactivate %s 1'; do
  for result in requested succeeded; do grep -qxF "staff.${change/\%s/$result}" <<<"$staff_rows"; done
done
if grep -q failed <<<"$staff_rows"; then exit 1; fi
told="$(old_members -d identity <<<"SELECT count(*) FROM identity.audit_event told WHERE told::text ~ 'code=|example\.test'")"
[[ "$told" == 0 ]]
if compose logs identity-api identity-api-2 | grep -E 'code=|"level":"ERROR"'; then exit 1; fi
# The audit chain takes the record when foundation-api starts and every hour: whole, and each row as it is.
record="$(old_members -d identity <<<"SELECT md5(string_agg(concat_ws('|', event_id, action, actor_staff_id, actor_subject, object_id, before, after, reason, result, change_id), E'\n' ORDER BY event_id)) FROM identity.audit_event")"
compose restart foundation-api foundation-api-2
soon() { for _ in {1..45}; do if "$@"; then return; fi; sleep 2; done; return 1; }
chained() {
  local rows
  rows="$(old_members -d foundation <<<"SELECT md5(string_agg(concat_ws('|', event_id, action, actor_staff_id, actor_subject, object_id, before, after, reason, result, change_id), E'\n' ORDER BY event_id)) FROM audit.event WHERE source = 'identity'")"
  [[ "$rows" == "$record" ]]
}
soon chained
# The members' passwords are looked at a minute after the member service starts, and what the login server answers is read.
looked() { compose logs member-api | grep "message\":\"members' passwords held against the audit"; }
soon looked
if compose logs member-api | grep "set past the member service"; then exit 1; fi
# Both sides of the flow's visit are told of it a day before: the member service looks as it starts, and every five minutes.
due() { old_members -d foundation <<<"SELECT count(*) FROM member.conversation_visit WHERE state = 'agreed' AND starts_at <= now() + interval '24 hours'" | grep -x 1; }
soon due
compose restart member-api
reminded() { old_members -d foundation <<<"SELECT count(*) FROM member.notification WHERE kind = 'visit_in_a_day'" | grep -x 2; }
soon reminded
# A run of the configuration after it leaves the rights the console gave.
rights() { at "$ISSUER_HOST" /zitadel.authorization.v2.AuthorizationService/ListAuthorizations --header "Authorization: Bearer $TF_VAR_admin_token" --json '{}' |
  jq -c '[.authorizations[] | [.user.id, .project.id, .state, ([.roles[]?.key] | sort)]] | sort'; }
given="$(rights)"
once "${passed[@]}" identity-config
kept="$(rights)"
[[ "$kept" == "$given" ]]

kept_as "argon2id m=19456,t=2,p=1"  # each member signed in with the old password, which the login server then keeps its own way

echo "== a login server that stopped is seen"
# By the question AWS asks each copy (infra/aws/identity.tf): a Zitadel that died, one that hangs, and one that comes back,
# also to a login that came up before it.
question="$(contract '.ecs.health_checks.login[1:][]')"
mapfile -t question <<<"$question"
well() { compose exec -T login "${question[@]}" 2>/dev/null; }
unwell() { ! well; }
well
compose pause zitadel; soon unwell; compose unpause zitadel; soon well
compose stop --timeout 30 zitadel; soon unwell
compose restart --timeout 30 login; soon unwell
compose start zitadel; soon well

echo "== the daily standing run"
# The secrets the contract lets the run's role read (infra/aws/member-standing.tf), and no other: a run that asks for
# another is refused, as AWS refuses it.
contract '.database.foundation as $db | [.secrets.declared | to_entries[] | select(.value.readers | index("aws:member_standing")) | .key as $name
  | ([$db | to_entries[] | select(.value == $name) | .key | rtrimstr("_secret")] | first) as $role
  | {Name: $name, SecretString: (if $role then ({username: $db["\($role)_username"], password: env.SECRET, host: "db", port: 5432, dbname: $db.name} | tojson)
                                 else env.SECRET end)}] | tojson' |
  compose exec -T aws python -c "
import boto3, json, sys
at = {'endpoint_url': 'http://127.0.0.1:5000', 'region_name': '$REGION', 'aws_access_key_id': 'e2e', 'aws_secret_access_key': 'e2e'}
for secret in json.load(sys.stdin): boto3.client('secretsmanager', **at).create_secret(**secret)"
# standing <tax office's code> <what the run's counts must say> <whether the listing is out after it, and how many the public sees>
standing() {
  local counts status
  tax_office_says "$1"
  once standing >"$RUN/standing.log" 2>&1 || { cat "$RUN/standing.log"; return 1; }
  counts="$(sed -n 's/.*member standing: //p' "$RUN/standing.log" | tail -1)"
  status="$(compose exec -T db psql --no-psqlrc --set ON_ERROR_STOP=1 -At -U "$DB_ADMIN" -d foundation -c 'SELECT publication FROM listing.listing')"
  status+=" $(at "$API_HOST" /v1/listings | jq '.items | length')"
  echo "the tax office says '$1': $counts, the listing is $status seen"
  { [[ "$status" == "$3" ]] && jq -e "$2" >/dev/null <<<"$counts"; } || { cat "$RUN/standing.log"; return 1; }
}
standing "" '.businesses_asked == 1 and .businesses_unknown == 1 and .business_ended == 0' "published 1"
standing 02 '.businesses_paused == 1 and .business_ended == 0' "published 0"
standing 01 '.businesses_changed == 1 and .listings_closed == 0' "published 1"
standing 03 '.business_ended == 1 and .listings_closed == 1' "closed 0"
echo "== the lanes"
lanes() {
  jq -ers '(.[0].images | .postgres, .authz, .issuer, .catalog), (.[1] | .matching, .documents | select(contains("@")))' \
    "$platform/config/lakekeeper-canary.contract.json" "$images" | xargs bash "$root/scripts/ci/docker-pull.sh"
  (cd "$here/lanes" && dirname -- */lane.py) | xargs python3 "$here/lanes/run.py" "$images" "$RUN"
}
lanes >"$RUN/lanes.log" 2>&1 || { cat "$RUN/lanes.log"; exit 1; }
grep '^lanes: ' "$RUN/lanes.log"
compose down --volumes --timeout 1
