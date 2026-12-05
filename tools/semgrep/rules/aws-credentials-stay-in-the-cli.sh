#!/usr/bin/env bash
# Fixture for tools/semgrep/rules/aws-credentials-stay-in-the-cli.yml (`opengrep scan --test`). Not run.
# ruleid: aws-credentials-stay-in-the-cli
aws configure export-credentials --profile operator --format env > creds.env
# ruleid: aws-credentials-stay-in-the-cli
docker run --rm -v "$HOME/.aws:/root/.aws:ro" aws-cli:local s3 ls
# ok: aws-credentials-stay-in-the-cli
aws ssm start-session --target "ecs:cluster_task_runtime" --document-name AWS-StartPortForwardingSession
# ok: aws-credentials-stay-in-the-cli
docker run --rm -e HOME=/tmp -e AWS_ACCESS_KEY_ID -e AWS_DEFAULT_REGION=auto tool:local
