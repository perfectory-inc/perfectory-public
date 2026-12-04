#!/usr/bin/env bash
# The vendor's RAON K agent in a container of its own (the contract's files.task.agent, W123o): the display and the
# agent, as the agent's own user, apart from the task's container where the lane runner, the batch and the publisher
# hold the database URL, the lane's writer pair and the task role's credential URI. The container starts this under
# `env -i` (the agent's entry_point), so nothing here holds what ECS puts in every container's environment.
#
# The agent says when it listens ("[AGENT] Opened http port. : <port>" on its standard output): that output goes to
# the one directory the two containers share, where raon-batch-entrypoint.sh waits for the line. A stop signal ends the
# display and the agent with status 0: the task's container has ended, and Dagster Pipes fails a run whose task has
# any container ending otherwise (dagster-aws 0.29.27 PipesECSClient). Either one ending first ends this with its
# status.
set -euo pipefail

display="${DISPLAY:?set by the entry point of the agent}"
ready_file="${RAON_AGENT_READY_FILE:-/run/raon-agent/agent.out}"

# shellcheck disable=SC2329 # invoked by the trap below
stop() {
  kill "${xvfb_pid:-}" "${agent_pid:-}" >/dev/null 2>&1 || true
  exit 0
}
trap stop TERM INT

Xvfb "${display}" -screen 0 1280x720x24 >/tmp/raon-xvfb.out 2>/tmp/raon-xvfb.err &
xvfb_pid=$!

/opt/raonk-2018/raonk-2018 --no-sandbox >"${ready_file}" 2>/tmp/raon-agent.err &
agent_pid=$!

status=0
wait -n "${xvfb_pid}" "${agent_pid}" || status=$?
echo "the RAON agent's container: the display or the agent ended (status ${status})" >&2
tail -n 20 /tmp/raon-agent.err >&2 || true
kill "${xvfb_pid}" "${agent_pid}" >/dev/null 2>&1 || true
exit "${status}"
