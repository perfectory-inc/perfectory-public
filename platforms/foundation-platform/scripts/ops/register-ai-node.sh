#!/usr/bin/env bash
# A one-off deploy step (config/deploy-steps.contract.json register-ai-node, root ADR-0643): registers this host as
# the AI node, a Systems Manager hybrid node, with the activation the coordinator set through
# `foundation-release.sh env-set ai-node-activation`, and deletes that file. From then on AWS keeps the node
# (infra/aws ai-node.tf). The step, this script and its group go once the node is registered (cleanup ledger, W133).
#
# Prints one line: registered / waiting; exits non-zero when registration fails (the next deploy runs it again).
set -Eeuo pipefail

env_file="${REGISTER_AI_NODE_ENV_FILE:-/etc/foundation-platform/ai-node-activation.env}"
registration="${REGISTER_AI_NODE_REGISTRATION:-/var/lib/amazon/ssm/registration}"
work="${REGISTER_AI_NODE_WORK:-/var/cache/perfectory-ai-node}"
region=ap-northeast-2
# platforms/intelligence-platform/config/ai-node.contract.json agents.amazon-ssm-agent (a test holds them equal): the
# deploy carries only this platform, and the agent must be there before the node's playbook can run at all.
agent_version=3.3.5828.0
agent_url=https://s3.ap-northeast-2.amazonaws.com/amazon-ssm-ap-northeast-2/3.3.5828.0/debian_amd64/amazon-ssm-agent.deb
agent_sha256=7894f86a1d19dda791394ebc651daaa51d3d2c36a9d53a20f98adaf1b386d92f

if [[ -s "${registration}" ]]; then
  rm -f -- "${env_file}"
  printf 'register-ai-node: registered (already)\n'
  exit 0
fi
if [[ ! -f "${env_file}" ]]; then
  printf 'register-ai-node: waiting (no activation in %s yet)\n' "${env_file}"
  exit 0
fi

installed="$(dpkg-query -W -f='${Version}' amazon-ssm-agent 2>/dev/null || true)"
if [[ "${installed}" != "${agent_version}"* ]]; then
  install -d -m 0700 "${work}"
  curl -fsSL --retry 3 -o "${work}/amazon-ssm-agent.deb" "${agent_url}"
  printf '%s  %s\n' "${agent_sha256}" "${work}/amazon-ssm-agent.deb" | sha256sum --check --quiet -
  DEBIAN_FRONTEND=noninteractive apt-get install -y -q "${work}/amazon-ssm-agent.deb" >/dev/null
fi

# Values never reach the output; the code lives only as long as this run.
id="$(sed -n 's/^FOUNDATION_PLATFORM_AI_NODE_ACTIVATION_ID=//p' "${env_file}")"
code="$(sed -n 's/^FOUNDATION_PLATFORM_AI_NODE_ACTIVATION_CODE=//p' "${env_file}")"
if [[ -z "${id}" || -z "${code}" ]]; then
  printf 'register-ai-node: %s lacks the activation id or code\n' "${env_file}" >&2
  exit 1
fi
amazon-ssm-agent -register -y -id "${id}" -code "${code}" -region "${region}" >/dev/null 2>&1
unset code
systemctl restart amazon-ssm-agent
rm -f -- "${env_file}"
printf 'register-ai-node: registered\n'
