#!/usr/bin/env bash
# Registers this host as the AI node, a Systems Manager hybrid node, once (root ADR-0643). It runs as root from
# stdin (`sudo -S -p '' bash -s`), the activation's two NAME=value lines exported before it in the same stream, so
# the code is on no command line, screen or file of the laptop; a group file (the retired host deploy's
# env-set ai-node-activation) is read when the environment holds none. From then on AWS keeps the node
# (infra/aws ai-node.tf). This script and its group go once the node is registered.
#
# Prints one line: registered <managed node id> / waiting; exits non-zero when registration fails.
set -Eeuo pipefail
# bash reads this script from stdin as it runs, so every command that could read stdin gets </dev/null instead.

env_file="${REGISTER_AI_NODE_ENV_FILE:-/etc/foundation-platform/ai-node-activation.env}"
registration="${REGISTER_AI_NODE_REGISTRATION:-/var/lib/amazon/ssm/registration}"
work="${REGISTER_AI_NODE_WORK:-/var/cache/perfectory-ai-node}"
region=ap-northeast-2
# platforms/intelligence-platform/config/ai-node.contract.json agents.amazon-ssm-agent (a test holds them equal): the
# deploy carries only this platform, and the agent must be there before the node's playbook can run at all.
agent_version=3.3.5828.0
agent_url=https://s3.ap-northeast-2.amazonaws.com/amazon-ssm-ap-northeast-2/3.3.5828.0/debian_amd64/amazon-ssm-agent.deb
agent_sha256=7894f86a1d19dda791394ebc651daaa51d3d2c36a9d53a20f98adaf1b386d92f

node_id() { sed -n 's/.*"ManagedInstanceID":"\([^"]*\)".*/\1/p' "${registration}"; }

if [[ -s "${registration}" ]]; then
  rm -f -- "${env_file}"
  printf 'register-ai-node: registered (already) %s\n' "$(node_id)"
  exit 0
fi
id="${FOUNDATION_PLATFORM_AI_NODE_ACTIVATION_ID:-}"
code="${FOUNDATION_PLATFORM_AI_NODE_ACTIVATION_CODE:-}"
unset FOUNDATION_PLATFORM_AI_NODE_ACTIVATION_CODE
if [[ -z "${id}" && -f "${env_file}" ]]; then
  id="$(sed -n 's/^FOUNDATION_PLATFORM_AI_NODE_ACTIVATION_ID=//p' "${env_file}")"
  code="$(sed -n 's/^FOUNDATION_PLATFORM_AI_NODE_ACTIVATION_CODE=//p' "${env_file}")"
fi
if [[ -z "${id}" && -z "${code}" ]]; then
  printf 'register-ai-node: waiting (no activation given)\n'
  exit 0
fi

installed="$(dpkg-query -W -f='${Version}' amazon-ssm-agent 2>/dev/null || true)"
if [[ "${installed}" != "${agent_version}"* ]]; then
  install -d -m 0700 "${work}"
  curl -fsSL --retry 3 -o "${work}/amazon-ssm-agent.deb" "${agent_url}"
  printf '%s  %s\n' "${agent_sha256}" "${work}/amazon-ssm-agent.deb" | sha256sum --check --quiet -
  DEBIAN_FRONTEND=noninteractive apt-get install -y -q "${work}/amazon-ssm-agent.deb" >/dev/null </dev/null
fi

# Values never reach the output; the code lives only as long as this run (the agent takes it as its argument for
# the registration call alone, and the activation registers one node once).
if [[ -z "${id}" || -z "${code}" ]]; then
  printf 'register-ai-node: the activation lacks its id or code\n' >&2
  exit 1
fi
amazon-ssm-agent -register -y -id "${id}" -code "${code}" -region "${region}" >/dev/null 2>&1 </dev/null
unset code
systemctl restart amazon-ssm-agent </dev/null
rm -f -- "${env_file}"
printf 'register-ai-node: registered %s\n' "$(node_id)"
