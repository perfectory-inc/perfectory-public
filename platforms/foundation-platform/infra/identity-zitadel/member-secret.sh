#!/bin/sh
# Gives the member web's application a client secret, once, and puts it in the state where an application made with one
# has it: the provider learns a secret only as it makes an application. Zitadel takes a request with or without it until
# auth_method_type asks for it, so the web sends it a release before it is asked. Run before the apply that writes the
# outputs; an application that has its secret, or is not made yet, is left alone.
set -eu
: "${TF_VAR_admin_token:?}" "${TF_VAR_issuer_host:?}" "${TF_VAR_zitadel_host:?}" "${TF_VAR_zitadel_port:?}"
ours='.resources[]? | select(.type == "zitadel_application_oidc" and .name == "member") | .instances[] | select(.index_key == "gongzzang") | .attributes'
state=$(tofu state pull)
address=$(printf '%s' "$state" | jq -r "$ours"' | select((.client_secret // "") == "") | "projects/\(.project_id)/apps/\(.id)"')
[ -n "$address" ] || exit 0
organization=$(printf '%s' "$state" | jq -er "$ours | .org_id")
answer=$(curl -sS -H "Authorization: Bearer $TF_VAR_admin_token" -H "x-zitadel-instance-host: $TF_VAR_issuer_host" \
  -H "x-zitadel-orgid: $organization" --json '{}' \
  "http://$TF_VAR_zitadel_host:$TF_VAR_zitadel_port/management/v1/$address/oidc_config/_generate_client_secret")
SECRET=$(printf '%s' "$answer" | jq -er '.clientSecret') || {
  why=$(printf '%s' "$answer" | jq -c '{code, message}')
  echo "identity config: Zitadel made no client secret: $why" >&2
  exit 1
}
export SECRET
printf '%s' "$state" | jq "($ours | .client_secret) = env.SECRET | .serial += 1" | tofu state push -
echo "identity config: the member web's application has a client secret"
