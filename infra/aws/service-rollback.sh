#!/usr/bin/env bash
# After a check failed on a service's new definition (identity.tf identity_sign_in_proof): puts the service back on the
# task definition its newest completed deployment replaced and waits until it is stable. ECS rolls back only a
# deployment that has not completed (the circuit breaker: tasks that do not start or stay healthy; deployment alarms:
# within the bake time; StopServiceDeployment: PENDING or IN_PROGRESS), and lifecycle hooks need blue/green behind a
# load balancer or Service Connect; the check runs after the deployment completed. Deployment alarms on the edge probe's
# sign-in alarm do not replace it: ECS ignores the alarms for a whole deployment when one is already in ALARM at its start
# (the fix after a broken sign-in), and the probe walks the public issuer, old and new copies alike. The service then differs from the
# state, so the next apply deploys the definition again and checks it again.
#
# Environment: REGION, CLUSTER, SERVICE. AWS_PROFILE is the applier's.
set -euo pipefail

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
since="$(date -u -d '-1 day' +%Y-%m-%dT%H:%M:%SZ)"
# Every page's names, whatever line each is on (read stops only at the end, so it answers 1).
read -r -d '' -a arns < <(aws ecs list-service-deployments --region "$REGION" --cluster "$CLUSTER" --service "$SERVICE" \
  --status SUCCESSFUL --created-at "after=$since" --query 'serviceDeployments[].serviceDeploymentArn' --output text) || true
if [ "${#arns[@]}" -eq 0 ] || [ "${arns[0]}" = None ]; then
  printf 'FAIL rollback: %s completed no deployment in the last day\n' "$SERVICE" >&2
  exit 1
fi
# DescribeServiceDeployments takes at most 20; ListServiceDeployments names no order, so the newest is chosen here.
for ((i = 0; i < ${#arns[@]}; i += 20)); do
  aws ecs describe-service-deployments --region "$REGION" --service-deployment-arns "${arns[@]:i:20}" --output json >"$work/$i.json"
done
source_revision="$(python3 -c 'import datetime, json, pathlib, sys
deployments = [d for path in pathlib.Path(sys.argv[1]).glob("*.json")
               for d in json.loads(path.read_text(encoding="utf-8"))["serviceDeployments"]]
newest = max(deployments, key=lambda d: datetime.datetime.fromisoformat(d["createdAt"]))
print((newest.get("sourceServiceRevisions") or [{"arn": ""}])[0]["arn"])' "$work")"
if [ -z "$source_revision" ]; then
  printf 'FAIL rollback: the newest deployment of %s replaced no revision\n' "$SERVICE" >&2
  exit 1
fi
previous="$(aws ecs describe-service-revisions --region "$REGION" --service-revision-arns "$source_revision" \
  --query 'serviceRevisions[0].taskDefinition' --output text)"
printf 'rollback: %s goes back to %s\n' "$SERVICE" "${previous##*/}"
aws ecs update-service --region "$REGION" --cluster "$CLUSTER" --service "$SERVICE" --task-definition "$previous" \
  --query 'service.taskDefinition' --output text >/dev/null
aws ecs wait services-stable --region "$REGION" --cluster "$CLUSTER" --services "$SERVICE"
printf 'rollback: %s runs %s\n' "$SERVICE" "${previous##*/}"
