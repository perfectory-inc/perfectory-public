#!/usr/bin/env bash
# The console's cutover on the host (contract staff.console_cutover, W130c): once the AWS staff task serves the console
# (it joins the console tunnel), the host's console stops, so the tunnel has one connector and the gateway one writer.
#
#   console-on-aws.sh <foundation-runtime.sh>
#
# Exits 0 when the console is on AWS (after stopping the host's dawneer and console-tunnel), 1 when the host serves it;
# foundation-release.sh start_console starts the host's console only on 1.
set -Euo pipefail

runtime="${1:?usage: console-on-aws.sh <foundation-runtime.sh>}"
contract="$(dirname "${BASH_SOURCE[0]}")/../../config/aws-platform.contract.json"
python3 -I -c 'import json, sys; sys.exit(0 if json.load(open(sys.argv[1], encoding="utf-8"))["staff"]["console_cutover"] else 1)' \
  "${contract}" || exit 1
"${runtime}" --profile console rm --stop --force dawneer console-tunnel \
  || printf 'console: could not stop the host console; the AWS staff task serves it\n' >&2
printf 'console: on AWS (staff.console_cutover); the host console is stopped\n'
exit 0
