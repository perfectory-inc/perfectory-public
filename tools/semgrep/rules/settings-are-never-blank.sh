#!/usr/bin/env bash
# Fixture for tools/semgrep/rules/settings-are-never-blank.yml (`opengrep scan --test`). Not run.

# ruleid: settings-are-never-blank
Environment=FOUNDATION_PLATFORM_LAKEHOUSE_TABLES=
# ruleid: settings-are-never-blank
FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT=
# ok: settings-are-never-blank
Environment=FOUNDATION_PLATFORM_LAKEHOUSE_TABLES=none
# ok: settings-are-never-blank
FOUNDATION_PLATFORM_R2_LAKEHOUSE_REGION=auto
# ok: settings-are-never-blank
# FOUNDATION_PLATFORM_R2_LAKEHOUSE_ACCOUNT_ID=
