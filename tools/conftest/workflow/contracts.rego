# Repository contracts for the GitHub Actions workflows under .github/workflows, evaluated by
# `conftest test --combine` (scripts/guard/check-workflow-policy.sh) over the documents Conftest's
# YAML parser reads (root ADR-0422). Every rule reads parsed values, so quoting, flow maps, anchors
# and key spacing cannot hide a key from it. General Actions security (pinned SHAs and digests,
# persisted credentials, dangerous triggers) is zizmor's (scripts/guard/zizmor-workflows.sh).
#
# What each family prevents:
# - permissions: a public workflow's token writing to the repository. Every map is exactly
#   `contents: read`; four reviewed jobs add one named write (root ADR-0269, ADR-0271, ADR-0276,
#   ADR-0421), each only in its own file and on its own triggers. One job writes contents: main-health.yml's
#   `revert` (root ADR-0661 덧붙임 2026-12-18, main_revert_job below). The AWS workflows (root ADR-0627)
#   take an OIDC token without signing, in their named jobs only: aws-plan.yml's plan job on a worker
#   branch's push (root ADR-0661), aws-apply.yml's stack jobs after the release build.
# - secrets/vars/OIDC: a public workflow reading a secret a fork pull request could exfiltrate. The
#   exceptions are the R2 compiler cache's names in its three workflows (root ADR-0294) and the edge environment's.
# - triggers and the terminal job: a required check that never starts in the merge queue (root
#   ADR-0155), or a gate that reports green without its jobs (identity-ci once named one test inside
#   one lane target, so `live_provisioning` never ran — root ADR-0011).
# - the Action allowlist: a third-party Action outside the audited list (tools/github/selected-actions.json), in a
#   workflow or in one of this repository's own composite Actions (.github/actions/<name>/action.yml), the only local
#   Actions a workflow may use (root ADR-0155 덧붙임 2026-12-18).
# - the Rust setup: a job that runs cargo without ./.github/actions/rust-setup first, or installs or caches Rust
#   another way (root ADR-0155).
# - the pinned release binaries cache: a workflow naming the cache's path itself instead of
#   ./.github/actions/pinned-cache, whose one key the fetcher's refusal relies on (root ADR-0197).
#   No ruleset requires a check before launch (root ADR-0661), so no context is matched against one.
#
# `data.context`: `area_dirs` (tools/areas.contract.json) and `selected_actions` (the audited third-party Actions).
package workflow

import rego.v1

# GitHub-hosted only. ubuntu-24.04-arm builds what AWS runs on Graviton natively (root ADR-0620).
trusted_runners := {"ubuntu-24.04", "ubuntu-24.04-arm", "windows-2022"}

terminal_run := "bash scripts/ci/require-successful-needs.sh"

scoped_terminal_if := "${{ always() && (needs.scope.result != 'success' || needs.scope.outputs.affected == 'true') }}"

# CI's compiler cache (root ADR-0294 path B): the endpoint and the store's pair (the repository's pair reads,
# environment ci-cache-write's writes). foundation-ci reads it; the release build and the cache's fill workflow
# (main only) write it.
sccache_secrets := {"SCCACHE_R2_ENDPOINT", "CI_SCCACHE_ACCESS_KEY_ID", "CI_SCCACHE_SECRET_ACCESS_KEY"}

compiler_cache_fill := "ci-compiler-cache-fill.yml"

compiler_cache_workflows := {"foundation-ci.yml", "foundation-release-build.yml", compiler_cache_fill}

# Root ADR-0637: the secrets of GitHub environment cloudflare-prod (main only, no admin bypass), which only the
# edge workflow's jobs that enter that environment read.
edge_secrets := {"PERFECTORY_CI_EDGE_APPLY_TOKEN", "PERFECTORY_CI_WORKERS_DEPLOY_TOKEN", "CLOUDFLARE_ACCOUNT_ID", "PERFECTORY_CI_TOFU_STATE_TOKEN_ID", "PERFECTORY_CI_TOFU_STATE_TOKEN"}

edge_environment := "cloudflare-prod"

foundation_gate_if := "${{ env.FOUNDATION_CI_GATE_SELECTED == 'true' }}"

main_only_if := "${{ github.ref == 'refs/heads/main' }}"

# Only main writes the shared caches (a w/ branch's pre-check reads them; 2e03fc2b3, the CI middle option).
cache_writer_if := "github.ref == 'refs/heads/main'"

# Conditional steps are reviewed diagnostic, cleanup or cache steps; a gate step cannot be changed
# to `if: false` and still report green. Each pair is a step name and its exact condition.
conditional_steps := {
	["Upload supply-chain artifacts", "always()"],
	["Clean Compose resources", "always()"],
	["Clean Kafka compose resources", "always()"],
	["Dump API log on failure", "failure()"],
	["Prepare npm advisory fix", "failure()"],
	["Upload Playwright report (on failure)", "failure()"],
	["Check every generated file", "${{ !cancelled() }}"],
	["Check documents", "${{ !cancelled() }}"],
	["Check ADR names, headings and numbers", "${{ !cancelled() }}"],
	["Publish document reports to the job summary", "${{ !cancelled() }}"],
	["Set up Rust", foundation_gate_if],
	["Set up pnpm", foundation_gate_if],
	["Set up Node", foundation_gate_if],
	["Locate pnpm store", foundation_gate_if],
	["Restore pnpm store", foundation_gate_if],
	["Save pnpm store", main_only_if],
	["Save sqlx-cli", main_only_if],
	["Fill pinned release binaries", cache_writer_if],
	["Restore apt package cache", foundation_gate_if],
	["Save apt package cache", apt_cache_save_if],
	# Root ADR-0627: the plan role only on a pull request from a branch of this repository and in the merge queue (its
	# 2026-12-15 addendum, W136); the alarm when an AWS job failed.
	["Assume the plan role", "${{ github.event_name == 'push' && startsWith(github.ref, 'refs/heads/w/') }}"],
	["Tell the alarm channel the apply failed", "${{ failure() }}"],
	# Root ADR-0633: the Lakekeeper canary reads its secret and runs only when prod's plan changes its inputs
	# (terraform_data.canary_inputs, the 2026-12-03 addendum); the apply role again, for the alarm, when it failed (the
	# canary role only reads its secret).
	["Assume the canary role", "${{ contains(fromJSON(steps.prod.outputs.changed), 'terraform_data.canary_inputs') }}"],
	["Run the canary", "${{ contains(fromJSON(steps.prod.outputs.changed), 'terraform_data.canary_inputs') }}"],
	["Assume the apply role again (the canary role only reads its secret)", "${{ failure() }}"],
	# W128b: Lakekeeper prod applies only when the canary job's plan of it changes anything (the 2026-12-04 addendum).
	["Plan and apply when prod's plan changes", "${{ needs.lakekeeper-canary.outputs.prod_changes == 'true' }}"],
	# NV-8: the build-cache manifests a main release build pushed are attested; a build that pushed none has nothing to sign.
	["Attest the build cache it pushed (NV-8)", "${{ steps.buildcache.outputs.pushed == 'true' }}"],
	# aws-raon signs the RAON image and the amd64 publisher only when it built them (86f3f4d69).
	["Attest the RAON task image and the amd64 publisher it built", "${{ steps.raon.outputs.built == 'true' }}"],
}

# scripts/ci/apt-install.sh asks for a save only when it downloaded a set the restored cache lacked.
apt_cache_save_if := sprintf("${{ always() && env.PERFECTORY_APT_CACHE_SAVE != '' && %s }}", [cache_writer_if])

# --- the parsed workflows -----------------------------------------------------------------------

workflows contains [path, document] if {
	some entry in input
	path := entry.path
	not local_action_path(path)
	document := entry.contents
}

# This repository's composite Actions: .github/actions/<name>/action.yml, used as ./.github/actions/<name>.
local_actions contains [path, document] if {
	some entry in input
	path := entry.path
	local_action_path(path)
	document := entry.contents
}

local_action_path(path) if regex.match(`(^|/)\.github/actions/[a-z0-9-]+/action\.yml$`, replace(path, "\\", "/"))

local_action_names contains name if {
	some [path, _] in local_actions
	parts := split(replace(path, "\\", "/"), "/")
	name := parts[count(parts) - 2]
}

file_name(path) := name if {
	parts := split(replace(path, "\\", "/"), "/")
	name := parts[count(parts) - 1]
}

# A YAML 1.1 parser reads the bare key `on` as the boolean true.
triggers(document) := object.get(document, "on", object.get(document, "true", null))

trigger_names(document) := {name | some name, _ in triggers(document)}

jobs(document) := object.get(document, "jobs", {})

steps(job) := object.get(job, "steps", [])

schedule_only(document) if {
	names := trigger_names(document)
	"schedule" in names
	count(names - {"schedule", "workflow_dispatch"}) == 0
}

release_trigger(document) if {
	trigger_names(document) - {"workflow_dispatch"} == {"push"}
	triggers(document).push == {"branches": ["main"]}
	object.get(triggers(document), "workflow_dispatch", null) == null
}

# Root ADR-0627 §5: aws-apply.yml runs once the release build on main has finished, or by hand. The
# release build runs on no pull request, and the apply takes none of its artifacts.
# W126f item 7, W126g: codeql.yml analyzes main by schedule or by hand, never on a push (a superseded analysis left
# every main commit a cancelled check the host's deploy refused) nor a pull request (the merge queue is runner-bound).
codeql_trigger(document) if {
	trigger_names(document) == {"schedule", "workflow_dispatch"}
}

deploy_trigger(document) if {
	trigger_names(document) == {"workflow_run", "workflow_dispatch"}
	triggers(document).workflow_run == {"workflows": ["foundation-release-build"], "types": ["completed"], "branches": ["main"]}
	object.get(triggers(document), "workflow_dispatch", null) == null
}

# After each release build of main, by hand, and on a schedule: root ADR-0637's cloudflare-apply.yml applies the edge
# stacks after the same release build and plans them daily to tell drift; W123o's CI-health reports (main-health.yml,
# security-alerts.yml) run after it because GitHub runs this repository's schedules about once a day.
after_release_trigger(document) if {
	trigger_names(document) == {"workflow_run", "schedule", "workflow_dispatch"}
	triggers(document).workflow_run == {"workflows": ["foundation-release-build"], "types": ["completed"], "branches": ["main"]}
	object.get(triggers(document), "workflow_dispatch", null) == null
}

# The jobs of the AWS workflows that may take an OIDC token, by file (root ADR-0627 §5), the edge stacks' jobs and
# the Workers' deploy (root ADR-0637: perfectory-ci-cloudflare, environment cloudflare-prod, main only), and the
# CI-health workflows' alert jobs (W123): they assume perfectory-ci-alarm (environment ci-alarm, main only), which may
# only publish to the platform's alarm topic.
aws_oidc_jobs(path) := {"plan"} if {
	file_name(path) == "aws-plan.yml"
} else := {"platform", "lakekeeper-canary", "lakekeeper-prod", "ci", "ci-check", "ci-rollback", "ci-root"} if {
	file_name(path) == "aws-apply.yml"
} else := {"identity-edge", "shape-ledger", "lakehouse-bucket", "cdn", "workers"} if {
	file_name(path) == "cloudflare-apply.yml"
} else := {"alert"} if {
	file_name(path) == "main-health.yml"
} else := {"repository-alert"} if {
	file_name(path) == "dependency-advisories.yml"
} else := {"alert"} if {
	file_name(path) == "security-alerts.yml"
} else := {"write"} if {
	# Root ADR-0642 §2: the audit events' writer assumes its own role (perfectory-ci-audit, environment audit-events,
	# main only) to add GitHub's merged pull requests and applies to the audit bucket.
	file_name(path) == "audit-events.yml"
} else := {"check", "alert"} if {
	# Root ADR-0627 덧붙임 2026-12-09 (W133): the nightly ReadOnlyAccess check reads that one policy, and its alert
	# publishes, as perfectory-ci-alarm (environment ci-alarm, main only).
	file_name(path) == "read-only-access.yml"
} else := {"probe", "edge-alert"} if {
	# W138 2026-12-18: the by-PNU edge probe reads the gate samples as perfectory-ci-cloudflare (environment
	# cloudflare-prod, main only) and its alert publishes as perfectory-ci-alarm, in place of the retired host's
	# hourly monitor.
	file_name(path) == "edge-probe.yml"
} else := set()

aws_oidc_file(path) if count(aws_oidc_jobs(path)) > 0

# W123n: a CI-health alert job (main-health.yml, dependency-advisories.yml, security-alerts.yml, read-only-access.yml, edge-probe.yml) runs on its decide job's verdict, never on its
# ancestors' success. Without a status function GitHub adds success(), false once any earlier job failed: the red
# verdict the alarm is for, and run 47215116513's green-after-red, were skipped.
deny contains msg if {
	some [path, document] in workflows
	file_name(path) in {"main-health.yml", "dependency-advisories.yml", "security-alerts.yml", "read-only-access.yml", "edge-probe.yml"}
	some id, job in jobs(document)
	id in aws_oidc_jobs(path)
	object.get(job, "needs", null) != null
	not status_function(object.get(job, "if", ""))
	msg := sprintf("%s: job %s: an alert job's if needs !cancelled(), or a failed earlier job skips it", [path, id])
}

status_function(condition) if {
	is_string(condition)
	contains(condition, "!cancelled()")
}

status_function(condition) if {
	is_string(condition)
	contains(condition, "always()")
}

extra_writes(path, document) := {"id-token", "attestations", "packages"} if {
	file_name(path) == "foundation-release-build.yml"
	release_trigger(document)
} else := {"actions"} if {
	file_name(path) in {"ci-cache-budget.yml", "rerun-runner-failures.yml"}
	schedule_only(document)
} else := {"actions"} if {
	# W136 2026-12-11: the re-run also runs after each release build of main, so a build Sigstore's log failed is
	# re-run in minutes (GitHub runs the cron about every eight hours).
	file_name(path) == "rerun-runner-failures.yml"
	after_release_trigger(document)
} else := {"security-events", "id-token"} if {
	# Root ADR-0414 (revision 2026-11-25): the daily OSV scan of main files code scanning alerts; the
	# repository-drift alert takes the alarm role's token (aws_oidc_jobs).
	file_name(path) == "dependency-advisories.yml"
	schedule_only(document)
} else := {"security-events"} if {
	# W126f item 7: CodeQL files code scanning alerts from main (security-alerts.yml reads them, W123o).
	file_name(path) == "codeql.yml"
	codeql_trigger(document)
} else := {"id-token"} if {
	# W123: main's health alert takes the alarm role's token (aws_oidc_jobs).
	file_name(path) == "main-health.yml"
	after_release_trigger(document)
} else := {"security-events", "vulnerability-alerts", "id-token"} if {
	# W123o: the open code scanning and Dependabot alerts are read (only `read`: vulnerability-alerts has no write),
	# and their alert takes the alarm role's token (aws_oidc_jobs).
	file_name(path) == "security-alerts.yml"
	after_release_trigger(document)
} else := {"id-token", "pull-requests", "actions"} if {
	# Root ADR-0642 §2: the audit events' writer reads merged pull requests and aws-apply's runs (only `read`) and
	# takes its own role's token (aws_oidc_jobs), on its daily schedule or by hand.
	file_name(path) == "audit-events.yml"
	schedule_only(document)
} else := {"id-token"} if {
	# Root ADR-0627 덧붙임 2026-12-09 (W133): the nightly ReadOnlyAccess check and its alert take the alarm role's
	# token (aws_oidc_jobs), on their schedule or by hand.
	file_name(path) == "read-only-access.yml"
	schedule_only(document)
} else := {"id-token"} if {
	# W138: the edge probe and its alert take their roles' tokens (aws_oidc_jobs), on their schedule or by hand.
	file_name(path) == "edge-probe.yml"
	schedule_only(document)
} else := {"id-token"} if {
	file_name(path) == "aws-plan.yml"
	"push" in trigger_names(document)
} else := {"id-token"} if {
	file_name(path) == "aws-apply.yml"
	deploy_trigger(document)
} else := {"id-token"} if {
	file_name(path) == "cloudflare-apply.yml"
	after_release_trigger(document)
} else := set()

release_signer(path, document) if {
	file_name(path) == "foundation-release-build.yml"
	"id-token" in extra_writes(path, document)
}

# A report workflow (schedule and workflow_dispatch only, root ADR-0203), the release build and the
# AWS apply after it gate no pull request, so they carry no PR trigger and no required/* context.
scheduled(path, document) if schedule_only(document)

scheduled(path, document) if release_signer(path, document)

scheduled(path, document) if {
	file_name(path) == "aws-apply.yml"
	deploy_trigger(document)
}

# Root ADR-0294 path B (W126e): the compiler cache's one writer runs after each push to main and nightly; it gates
# no pull request.
scheduled(path, document) if {
	file_name(path) == compiler_cache_fill
	trigger_names(document) == {"push", "schedule"}
	triggers(document).push == {"branches": ["main"]}
}

scheduled(path, document) if {
	file_name(path) == "codeql.yml"
	codeql_trigger(document)
}

scheduled(path, document) if {
	file_name(path) in {"cloudflare-apply.yml", "main-health.yml", "rerun-runner-failures.yml", "security-alerts.yml"}
	after_release_trigger(document)
}

# --- permissions ----------------------------------------------------------------------------------

deny contains msg if {
	some [path, document] in workflows
	object.get(document, "permissions", null) != {"contents": "read"}
	msg := sprintf("%s: the top-level permissions must be exactly {contents: read}", [path])
}

deny contains msg if {
	some [path, document] in workflows
	some id, job in jobs(document)
	permissions := job.permissions
	not job_permissions_allowed(permissions, extra_writes(path, document))
	not main_revert_job(path, document, id, permissions)
	msg := sprintf("%s: job %s permissions must be contents: read plus only this file's reviewed write", [path, id])
}

# Root ADR-0661 덧붙임 2026-12-18 (owner): main-health.yml's `revert` job pushes a revert of the one commit
# main_health.py is certain turned main red, then dispatches the red workflows on it. It is the repository's only job
# whose token may write contents, so the security posture changes here: a GITHUB_TOKEN that can push to main (whose
# ruleset requires no check, ADR-0661) runs in this one job, on main's own triggers (after the release build, the cron,
# by hand; never a pull request), from main's code, and takes only actions: write besides (gh workflow run). What it
# pushes is `git revert` of a commit already on main, which may not be a revert itself and is reverted once only
# (scripts/ci/revert_culprit.py); the token cannot change workflow files (no `workflows` permission exists for it).
main_revert_job(path, document, "revert", permissions) if {
	file_name(path) == "main-health.yml"
	after_release_trigger(document)
	permissions == {"contents": "write", "actions": "write"}
}

job_permissions_allowed(permissions, extra) if {
	is_object(permissions)
	permissions.contents == "read"
	every key, value in object.remove(permissions, ["contents"]) {
		key in extra
		value in {"read", "write"} # reading what the file may write is less, never more
	}
}

deny contains msg if {
	some [path, document] in workflows
	not aws_oidc_file(path)
	some id, job in jobs(document)
	permissions := object.get(job, "permissions", {})
	is_object(permissions)
	("id-token" in object.keys(permissions)) != ("attestations" in object.keys(permissions))
	msg := sprintf("%s: job %s: a signing job takes id-token: write and attestations: write together", [path, id])
}

# An AWS workflow takes the OIDC token in its named jobs only, and none of them signs.
deny contains msg if {
	some [path, document] in workflows
	aws_oidc_file(path)
	some id, job in jobs(document)
	permissions := object.get(job, "permissions", {})
	is_object(permissions)
	"id-token" in object.keys(permissions)
	not id in aws_oidc_jobs(path)
	msg := sprintf("%s: job %s: only the jobs %v take the AWS role's token", [path, id, aws_oidc_jobs(path)])
}

deny contains msg if {
	some [path, document] in workflows
	some id, job in jobs(document)
	permissions := object.get(job, "permissions", {})
	is_object(permissions)
	"packages" in object.keys(permissions)
	not "id-token" in object.keys(permissions)
	msg := sprintf("%s: job %s: only the signing job may write the release package", [path, id])
}

# The release build signs in its named jobs only, in the one workflow whose identity the release is
# verified by: aws-images (the build cache of the AWS images of the commit, root ADR-0620), aws-raon (the one
# x86 task image, the V-World sweep's RAON step, W123h) and aws-record (those images and their record, once
# the builds are done). The data host's release job (build) went with the host (root ADR-0659). Any other
# signing job, or a second job under another name, is refused.
release_signing_jobs := {"aws-images", "aws-raon", "aws-record"}

deny contains msg if {
	some [path, document] in workflows
	not aws_oidc_file(path)
	signers := {id |
		some id, job in jobs(document)
		permissions := object.get(job, "permissions", {})
		is_object(permissions)
		"id-token" in object.keys(permissions)
	}
	count(signers) > 1
	count(signers - release_signing_jobs) > 0
	msg := sprintf("%s: only the release's named jobs may sign (%v)", [path, signers - release_signing_jobs])
}

# --- continue-on-error, fake-pass fallbacks, defaults ---------------------------------------------

# A command that swallows its own failure (`cmd || echo "not installed"`, `cmd || true`) turns a red
# step green; the two Gongzzang hooks that carried it passed every push without running. The same
# fallbacks are refused in lefthook.yml (tools/conftest/lefthook).
fake_pass_fallbacks := ["|| true", "|| echo", "CI enforces"]

deny contains msg if {
	some [path, document] in workflows
	walk(document, [location, value])
	count(location) > 0
	location[count(location) - 1] == "run"
	is_string(value)
	some line in split(value, "\n")
	not startswith(trim_space(line), "#")
	some fallback in fake_pass_fallbacks
	contains(line, fallback)
	msg := sprintf("%s: a run hides its own failure with `%s` (%v)", [path, fallback, location])
}

# A job that acts on production through the release's deploy scripts (it assumes an AWS role and runs
# scripts/deploy/) reads the tree as the release has it, its declared artifacts included: they are never committed,
# and generate-declared.sh writes them after the checkout (root ADR-0418). On 2026-12-03 cloudflare-apply's first
# `Deploy the Workers` (#1896) ran worker_autodeploy.py without them and failed on the missing
# config/r2-connections.contract.json (W123m).
deny contains msg if {
	some [path, document] in workflows
	some id, job in jobs(document)
	steps := object.get(job, "steps", [])
	some role in steps
	startswith(object.get(role, "uses", ""), "aws-actions/configure-aws-credentials@")
	some index, step in steps
	contains(object.get(step, "run", ""), "scripts/deploy/")
	not generated_before(steps, index)
	msg := sprintf("%s: job %s runs scripts/deploy/ without bash \"$GITHUB_WORKSPACE/scripts/ci/generate-declared.sh\" before it (root ADR-0418)", [path, id])
}

# The AWS account, its region and the CI roles' paths and names live once, in config/aws-platform.contract.json, which
# infra/aws-ci and infra/aws-ci-root make the roles from (SSOT item 8). A job names the roles it assumes with
# scripts/ci/aws-role.py (step id aws), so a workflow never writes an account number, a region or a role name, and
# no stale copy can point a job at another account.
deny contains msg if {
	some [path, document] in workflows
	some id, job in jobs(document)
	some step in object.get(job, "steps", [])
	startswith(object.get(step, "uses", ""), "aws-actions/configure-aws-credentials@")
	some field in ["role-to-assume", "aws-region"]
	value := object.get(object.get(step, "with", {}), field, "")
	not regex.match(`^\$\{\{ steps\.aws\.outputs\.[a-z_]+ \}\}$`, value)
	msg := sprintf("%s: job %s gives configure-aws-credentials %s %q, not steps.aws.outputs from scripts/ci/aws-role.py (the platform contract, SSOT item 8)", [path, id, field, value])
}

generated_before(steps, index) if {
	some earlier, step in steps
	earlier < index
	contains(object.get(step, "run", ""), "scripts/ci/generate-declared.sh")
}

# Debian packages come through scripts/ci/apt-install.sh, which skips what the runner has, installs
# from the package cache, probes mirrors and retries. On 2026-11-11 the runners could not resolve any
# ubuntu.com mirror and every bare `apt-get` in CI ran past 20 minutes and failed (#1267, #1313,
# #1323, #1329).
deny contains msg if {
	some [path, document] in workflows
	walk(document, [location, value])
	count(location) > 0
	location[count(location) - 1] == "run"
	is_string(value)
	some line in split(value, "\n")
	not startswith(trim_space(line), "#")
	regex.match(`(^|[^A-Za-z0-9_./-])apt(-get|-fast)?[ \t]`, line)
	msg := sprintf("%s: install Debian packages with bash \"$GITHUB_WORKSPACE/scripts/ci/apt-install.sh\", not apt (%v)", [path, location])
}

# Playwright's `--with-deps` and `install-deps` run their own `apt-get update`; its `--dry-run` only
# names the packages, for apt-install.sh to install.
deny contains msg if {
	some [path, document] in workflows
	walk(document, [location, value])
	count(location) > 0
	location[count(location) - 1] == "run"
	is_string(value)
	some line in split(value, "\n")
	not startswith(trim_space(line), "#")
	playwright_runs_apt(line)
	msg := sprintf("%s: Playwright installs no system packages itself; pass `install-deps --dry-run`'s list to scripts/ci/apt-install.sh (%v)", [path, location])
}

playwright_runs_apt(line) if contains(line, "--with-deps")

playwright_runs_apt(line) if {
	contains(line, "install-deps")
	not contains(line, "--dry-run")
}

deny contains msg if {
	some [path, document] in workflows
	walk(document, [location, _])
	count(location) > 0
	location[count(location) - 1] == "continue-on-error"
	msg := sprintf("%s: required workflows must not continue on error (%v)", [path, location])
}

deny contains msg if {
	some [path, document] in workflows
	some [where, defaults] in defaults_of(document)
	not admitted_defaults(defaults)
	msg := sprintf("%s: %s defaults must be exactly run.working-directory set to an area directory", [path, where])
}

defaults_of(document) := {entry |
	some entry in array.concat(
		[["top-level", document.defaults] | document.defaults],
		[[sprintf("job %s", [id]), job.defaults] | some id, job in jobs(document); job.defaults],
	)
}

admitted_defaults(defaults) if {
	object.keys(defaults) == {"run"}
	object.keys(defaults.run) == {"working-directory"}
	defaults.run["working-directory"] in {dir | some dir in data.context.area_dirs}
}

# --- secrets, variables and the OIDC channel --------------------------------------------------------

expressions(text) := [match[1] | some match in regex.find_all_string_submatch_n(`(?s)\$\{\{(.*?)\}\}`, text, -1)]

deny contains msg if {
	some [path, document] in workflows
	walk(document, [_, value])
	is_string(value)
	contains(value, "ACTIONS_ID_TOKEN")
	msg := sprintf("%s: public workflows must not reach the OIDC token channel", [path])
}

deny contains msg if {
	some [path, document] in workflows
	walk(document, [_, value])
	is_string(value)
	some expression in expressions(value)
	regex.match(`(^|[^A-Za-z0-9_])vars([^A-Za-z0-9_]|$)`, expression)
	msg := sprintf("%s: public workflows must not reference repository variables (%s)", [path, expression])
}

deny contains msg if {
	some [path, document] in workflows
	walk(document, [_, value])
	is_string(value)
	some expression in expressions(value)
	regex.match(`(^|[^A-Za-z0-9_])secrets([^A-Za-z0-9_]|$)`, expression)
	not admitted_secret_expression(path, expression)
	msg := sprintf("%s: public workflows must not reference secrets (%s)", [path, expression])
}

# Every mention of `secrets` in the expression is one of the file's admitted names: the compiler-cache names in
# compiler_cache_workflows, the edge environment's in cloudflare-apply.yml.
admitted_secret_expression(path, expression) if {
	admitted := admitted_secrets(path)
	mentions := regex.find_all_string_submatch_n(`(^|[^A-Za-z0-9_])secrets([^A-Za-z0-9_]|$)`, expression, -1)
	names := regex.find_all_string_submatch_n(`secrets\.([A-Za-z0-9_]+)`, expression, -1)
	count(mentions) == count(names)
	every name in names {
		name[1] in admitted
	}
}

admitted_secrets(path) := sccache_secrets if {
	file_name(path) in compiler_cache_workflows
} else := edge_secrets if {
	file_name(path) == "cloudflare-apply.yml"
}

# An environment secret is read only by a job that enters its environment: elsewhere it is empty, and the run would
# fail later and less clearly (root ADR-0637).
deny contains msg if {
	some [path, document] in workflows
	file_name(path) == "cloudflare-apply.yml"
	some id, job in jobs(document)
	walk(job, [_, value])
	is_string(value)
	some expression in expressions(value)
	regex.match(`(^|[^A-Za-z0-9_])secrets([^A-Za-z0-9_]|$)`, expression)
	object.get(job, "environment", null) != edge_environment
	msg := sprintf("%s: job %s reads the %s secrets without entering that environment", [path, id, edge_environment])
}

# --- triggers -------------------------------------------------------------------------------------

deny contains msg if {
	some [path, document] in workflows
	not is_object(triggers(document))
	msg := sprintf("%s: on must be a mapping of events", [path])
}

deny contains msg if {
	some [path, document] in workflows
	"pull_request" in trigger_names(document)
	triggers(document).pull_request != {"branches": ["main"]}
	msg := sprintf("%s: pull_request allows only branches: [main], so no filter can suppress a required check", [path])
}

deny contains msg if {
	some [path, document] in workflows
	"merge_group" in trigger_names(document)
	triggers(document).merge_group != null
	msg := sprintf("%s: merge_group admits no filter; it must run for every queued group", [path])
}

deny contains msg if {
	some [path, document] in workflows
	not scheduled(path, document)
	some event in ["pull_request", "merge_group"]
	not event in trigger_names(document)
	msg := sprintf("%s: a required workflow must run on %s (root ADR-0155)", [path, event])
}

# --- steps and runners ----------------------------------------------------------------------------

deny contains msg if {
	some [path, document] in workflows
	some id, job in jobs(document)
	some step in steps(job)
	condition := step["if"]
	not [object.get(step, "name", ""), condition] in conditional_steps
	msg := sprintf("%s: job %s: conditional step is not allowlisted: %v / %v", [path, id, object.get(step, "name", ""), condition])
}

deny contains msg if {
	some [path, document] in workflows
	some id, job in jobs(document)
	not object.get(job, "runs-on", null) in trusted_runners
	msg := sprintf("%s: job %s must use a literal trusted hosted runner (%v)", [path, id, object.get(job, "runs-on", null)])
}

# --- the required/* context and the terminal job ----------------------------------------------------

required_jobs(document) := {id |
	some id, job in jobs(document)
	is_string(job.name)
	startswith(job.name, "required/")
}

deny contains msg if {
	some [path, document] in workflows
	count(jobs(document)) == 0
	msg := sprintf("%s: has no jobs", [path])
}

deny contains msg if {
	some [path, document] in workflows
	scheduled(path, document)
	count(required_jobs(document)) != 0
	msg := sprintf("%s: a workflow that gates no pull request must not define a required/* context", [path])
}

deny contains msg if {
	some [path, document] in workflows
	not scheduled(path, document)
	count(required_jobs(document)) != 1
	msg := sprintf("%s: must define exactly one job-level required/* context", [path])
}

deny contains msg if {
	some [path, document] in workflows
	count(jobs(document)) == 1
	some id in required_jobs(document)
	jobs(document)[id]["if"]
	msg := sprintf("%s: the single required job must not be conditional", [path])
}

# The terminal job of a multi-job workflow: the only required/* job, it needs every other job and
# fails unless each one succeeded (scripts/ci/require-successful-needs.sh).
terminal(path, document) := [id, jobs(document)[id]] if {
	not scheduled(path, document)
	count(jobs(document)) > 1
	count(required_jobs(document)) == 1
	some id in required_jobs(document)
}

others(document, terminal_id) := {id | some id, _ in jobs(document); id != terminal_id}

scoped(document) if jobs(document).scope

deny contains msg if {
	some [path, document] in workflows
	[id, job] := terminal(path, document)
	scoped(document)
	object.get(job, "if", null) != scoped_terminal_if
	msg := sprintf("%s: a scoped terminal job must use the exact if: of root ADR-0324", [path])
}

deny contains msg if {
	some [path, document] in workflows
	[id, job] := terminal(path, document)
	not scoped(document)
	object.get(job, "if", null) != "${{ always() }}"
	msg := sprintf("%s: the terminal job must use exactly if: ${{ always() }}", [path])
}

deny contains msg if {
	some [path, document] in workflows
	[id, job] := terminal(path, document)
	some key in ["strategy", "env"]
	job[key]
	msg := sprintf("%s: the terminal job must not define %s", [path, key])
}

deny contains msg if {
	some [path, document] in workflows
	[id, job] := terminal(path, document)
	not terminal_steps(steps(job))
	msg := sprintf("%s: the terminal job must have one checkout step and one result step {name, env, working-directory: ., run: %s}", [path, terminal_run])
}

terminal_steps(all) if {
	count(all) == 2
	count([step | some step in all; checkout_step(step)]) == 1
	count([step | some step in all; result_step(step)]) == 1
}

checkout_step(step) if {
	object.keys(step) == {"uses", "with"}
	regex.match(`^actions/checkout@[0-9a-f]+$`, step.uses)
}

result_step(step) if {
	object.keys(step) == {"name", "env", "working-directory", "run"}
	step.run == terminal_run
	step["working-directory"] == "."
}

needs_list(job) := job.needs if is_array(job.needs)

needs_list(job) := [job.needs] if is_string(job.needs)

needs_list(job) := [] if not job.needs

deny contains msg if {
	some [path, document] in workflows
	[id, job] := terminal(path, document)
	needs := needs_list(job)
	not exact_needs(needs, others(document, id))
	msg := sprintf("%s: the terminal job must need every other job exactly once (needs %v, jobs %v)", [path, needs, others(document, id)])
}

exact_needs(needs, expected) if {
	count(needs) == count({need | some need in needs})
	{need | some need in needs} == expected
}

result_variable(id) := concat("", ["REQUIRED_RESULT_", upper(replace(id, "-", "_"))])

result_value(env, id) if regex.match(sprintf(`^\$\{\{\s*needs\.%s\.result\s*\}\}$`, [id]), env[result_variable(id)])

deny contains msg if {
	some [path, document] in workflows
	[id, job] := terminal(path, document)
	some step in steps(job)
	result_step(step)
	some other in others(document, id)
	not result_value(step.env, other)
	msg := sprintf("%s: terminal result mapping drift for %s (expected %s: ${{ needs.%s.result }})", [path, other, result_variable(other), other])
}

deny contains msg if {
	some [path, document] in workflows
	[id, job] := terminal(path, document)
	some step in steps(job)
	result_step(step)
	some key, _ in step.env
	not admitted_terminal_variable(document, id, key)
	msg := sprintf("%s: the terminal step passes %s, which is no result mapping or scope answer", [path, key])
}

admitted_terminal_variable(document, terminal_id, key) if {
	some other in others(document, terminal_id)
	key == result_variable(other)
}

admitted_terminal_variable(document, _, "CHANGE_SCOPE_RUN") if scoped(document)

admitted_terminal_variable(document, _, "CHANGE_SCOPE_SKIPPED") if scoped(document)

deny contains msg if {
	some [path, document] in workflows
	[id, job] := terminal(path, document)
	scoped(document)
	some step in steps(job)
	result_step(step)
	not regex.match(`^\$\{\{\s*needs\.scope\.outputs\.affected\s*\}\}$`, object.get(step.env, "CHANGE_SCOPE_RUN", ""))
	msg := sprintf("%s: the terminal step must pass CHANGE_SCOPE_RUN: ${{ needs.scope.outputs.affected }} (root ADR-0202)", [path])
}

deny contains msg if {
	some [path, document] in workflows
	[id, job] := terminal(path, document)
	some step in steps(job)
	result_step(step)
	skipped := step.env.CHANGE_SCOPE_SKIPPED
	not regex.match(`^\$\{\{\s*needs\.scope\.outputs\.skipped\s*\}\}$`, skipped)
	msg := sprintf("%s: CHANGE_SCOPE_SKIPPED must be ${{ needs.scope.outputs.skipped }} (root ADR-0324)", [path])
}

# --- Actions, across every workflow ------------------------------------------------------

uses_of(document) := {action |
	some _, job in jobs(document)
	action := job.uses
} | {action |
	some _, job in jobs(document)
	some step in steps(job)
	action := step.uses
} | {action |
	some step in object.get(object.get(document, "runs", {}), "steps", [])
	action := step.uses
}

# Workflows and this repository's composite Actions: an Action a composite uses is held to the same pins and list.
action_documents := workflows | local_actions

deny contains msg if {
	some [path, document] in workflows
	some action in uses_of(document)
	not is_string(action)
	msg := sprintf("%s: uses must be a string (%v)", [path, action])
}

deny contains msg if {
	some [path, document] in workflows
	some action in uses_of(document)
	action == ""
	msg := sprintf("%s: empty uses value", [path])
}

deny contains msg if {
	some [path, document] in action_documents
	some action in uses_of(document)
	is_string(action)
	startswith(action, "./")
	not local_action_used(action)
	msg := sprintf("%s: a local Action is one of .github/actions/<name> (%v), not %s", [path, local_action_names, action])
}

local_action_used(action) if {
	some name in local_action_names
	action == concat("", ["./.github/actions/", name])
}

deny contains msg if {
	some [path, document] in local_actions
	object.get(object.get(document, "runs", {}), "using", "") != "composite"
	msg := sprintf("%s: a local Action is a composite Action", [path])
}

# Pinning every Action and docker:// image is zizmor's `unpinned-uses`; a docker:// action is not an
# allowlisted Action, and GitHub-owned Actions are admitted by the repository's Actions policy.
third_party_actions contains action if {
	some [_, document] in action_documents
	some action in uses_of(document)
	is_string(action)
	action != ""
	not startswith(action, "./")
	not startswith(action, "docker://")
	not startswith(action, "actions/")
	not startswith(action, "github/")
}

# One pin per Action across every workflow: two SHAs of one Action is two versions of it drifting apart.
action_pins contains [name, ref] if {
	some [_, document] in action_documents
	some action in uses_of(document)
	is_string(action)
	not startswith(action, "./")
	not startswith(action, "docker://")
	[name, ref] := split(action, "@")
}

deny contains msg if {
	some [name, _] in action_pins
	refs := {pin[1] | some pin in action_pins; pin[0] == name}
	count(refs) > 1
	msg := sprintf("%s is pinned to more than one ref across workflows: %v", [name, refs])
}

selected_actions := {action | some action in data.context.selected_actions}

deny contains msg if {
	unlisted := third_party_actions - selected_actions
	count(unlisted) > 0
	msg := sprintf("workflows use third-party Actions outside tools/github/selected-actions.json: %v", [unlisted])
}

deny contains msg if {
	unused := selected_actions - third_party_actions
	count(unused) > 0
	msg := sprintf("tools/github/selected-actions.json admits Actions no workflow uses: %v", [unused])
}

# --- the Rust setup (root ADR-0155) ------------------------------------------------------------

rust_setup := "./.github/actions/rust-setup"

# A run line that calls cargo, rustup or cargo-deny (not a path or a word that merely contains them).
runs_rust(step) if regex.match(`(^|[^A-Za-z0-9_./-])(cargo|rustup)(\s|$|-deny)`, object.get(step, "run", ""))

installs_rust(step) if regex.match(`rustup\s+(toolchain|default|install|override)`, object.get(step, "run", ""))

installs_rust(step) if startswith(object.get(step, "uses", ""), "dtolnay/rust-toolchain")

# The toolchain and the dependency cache come only from the action, which a job takes once, before its first cargo step:
# the cache key hashes what the setup exports, and only main writes the cache.
deny contains msg if {
	some [path, document] in workflows
	some id, job in jobs(document)
	some index, step in steps(job)
	runs_rust(step)
	setups := [at | some at, each in steps(job); object.get(each, "uses", "") == rust_setup]
	not before(setups, index)
	msg := sprintf("%s: job %s: step %d runs cargo before %s", [path, id, index, rust_setup])
}

before(setups, index) if {
	some at in setups
	at < index
}

deny contains msg if {
	some [path, document] in workflows
	some id, job in jobs(document)
	count([step | some step in steps(job); object.get(step, "uses", "") == rust_setup]) > 1
	msg := sprintf("%s: job %s: takes %s more than once", [path, id, rust_setup])
}

deny contains msg if {
	some [path, document] in workflows
	some id, job in jobs(document)
	some step in steps(job)
	object.get(step, "uses", "") == rust_setup
	not object.get(object.get(step, "with", {}), "save", "") in {"main", "never"}
	msg := sprintf("%s: job %s: %s saves on main or never (save: main | never)", [path, id, rust_setup])
}

deny contains msg if {
	some [path, document] in workflows
	some id, job in jobs(document)
	some step in steps(job)
	rust_outside_the_action(step)
	msg := sprintf("%s: job %s: installs or caches Rust outside %s", [path, id, rust_setup])
}

rust_outside_the_action(step) if installs_rust(step)

rust_outside_the_action(step) if startswith(object.get(step, "uses", ""), "Swatinem/rust-cache@")

rust_outside_the_action(step) if contains(object.get(step, "run", ""), "rust-setup.sh")

# --- the pinned release binaries cache (root ADR-0197) ------------------------------------------------

pinned_cache := "./.github/actions/pinned-cache"

# The cache's path and key live only in the action; scripts/ci/fetch_pinned.py refuses to download in a job that did
# not restore it, so that order needs no rule here.
deny contains msg if {
	some [path, document] in workflows
	some id, job in jobs(document)
	some step in steps(job)
	contains(sprintf("%v", [object.get(step, "with", {})]), "perfectory/pinned")
	msg := sprintf("%s: job %s: names the pinned release binaries cache outside %s", [path, id, pinned_cache])
}

deny contains msg if {
	some [path, document] in workflows
	some id, job in jobs(document)
	some step in steps(job)
	object.get(step, "uses", "") == pinned_cache
	not object.get(object.get(step, "with", {}), "mode", "") in {"restore", "save"}
	msg := sprintf("%s: job %s: %s restores or saves (mode: restore | save)", [path, id, pinned_cache])
}
