# `conftest verify --policy tools/conftest/workflow`: each test plants one incident in a parsed
# workflow (as `conftest test --combine` hands it: a list of {path, contents}) or shows an accepted
# form. The end-to-end cases through actionlint and the parser are scripts/guard/workflow-policy-self-test.sh.
package workflow

import rego.v1

ctx := {
	"area_dirs": ["products/example"],
	"selected_actions": ["example/tool@1111111111111111111111111111111111111111"],
}

checkout := {"uses": "actions/checkout@2222222222222222222222222222222222222222", "with": {"persist-credentials": false}}

terminal_result_step := {
	"name": "Require every gate",
	"env": {"REQUIRED_RESULT_BUILD": "${{ needs.build.result }}", "REQUIRED_RESULT_TEST": "${{ needs.test.result }}"},
	"working-directory": ".",
	"run": "bash scripts/ci/require-successful-needs.sh",
}

# Conftest's YAML parser reads the bare `on` key as `true`; the fixture keeps that shape.
valid := {
	"name": "synthetic",
	"true": {"pull_request": {"branches": ["main"]}, "push": {"branches": ["main"]}},
	"permissions": {"contents": "read"},
	"defaults": {"run": {"working-directory": "products/example"}},
	"jobs": {
		"build": {"name": "Build", "runs-on": "ubuntu-24.04", "steps": [
			object.union(checkout, {"name": "Checkout"}),
			{"name": "Tool", "uses": "example/tool@1111111111111111111111111111111111111111"},
		]},
		"test": {"name": "Test", "runs-on": "windows-2022", "steps": [{"run": "echo synthetic"}]},
		"required": {
			"name": "required/example", "if": "${{ always() }}", "needs": ["build", "test"],
			"runs-on": "ubuntu-24.04", "steps": [checkout, terminal_result_step],
		},
	},
}

one(document) := [{"path": ".github/workflows/example.yml", "contents": document}]

named(name, document) := [{"path": concat("", [".github/workflows/", name]), "contents": document}]

with_job(id, field, value) := json.patch(valid, [{"op": "add", "path": sprintf("/jobs/%s/%s", [id, field]), "value": value}])

refused(inputs) if count(deny) > 0 with input as inputs with data.context as ctx

accepted(inputs) if count(deny) == 0 with input as inputs with data.context as ctx

test_valid_workflow_is_accepted if accepted(one(valid))

test_untrusted_runner_is_refused if refused(one(with_job("test", "runs-on", "macos-15")))

test_self_hosted_list_runner_is_refused if refused(one(with_job("test", "runs-on", ["self-hosted"])))

test_write_all_is_refused if refused(one(object.union(valid, {"permissions": "write-all"})))

test_contents_write_is_refused if refused(one(object.union(valid, {"permissions": {"contents": "write"}})))

test_job_write_permission_is_refused if {
	refused(one(with_job("build", "permissions", {"contents": "read", "pull-requests": "write"})))
}

test_missing_top_level_permissions_is_refused if refused(one(object.remove(valid, ["permissions"])))

test_continue_on_error_is_refused if refused(one(with_job("test", "continue-on-error", true)))

test_echo_fallback_is_refused if {
	refused(one(with_job("test", "steps", [{"run": "cargo check --workspace || echo \"cargo not installed locally\""}])))
}

test_true_fallback_is_refused if refused(one(with_job("test", "steps", [{"run": "cargo check --workspace || true"}])))

test_fallback_named_in_a_shell_comment_is_accepted if {
	accepted(rust_job([rust_setup_step, {"run": "# `|| true` would hide a real failure\ncargo check || exit 1"}]))
}

test_bare_apt_get_is_refused if {
	refused(one(with_job("test", "steps", [{"run": "sudo apt-get update\nsudo apt-get install -y postgresql-client"}])))
}

deploy_role := {"name": "Assume the role", "uses": "aws-actions/configure-aws-credentials@3333333333333333333333333333333333333333", "with": {
	"role-to-assume": "${{ steps.aws.outputs.apply }}",
	"aws-region": "${{ steps.aws.outputs.region }}",
}}

deploy_step := {"name": "Deploy", "run": "python3 platforms/foundation-platform/scripts/deploy/worker_autodeploy.py ci"}

generate_step := {"name": "Generate the declared artifacts", "run": "bash \"$GITHUB_WORKSPACE/scripts/ci/generate-declared.sh\""}

# The role's Action is one the context admits, so only the rule below can refuse.
deploy_ctx := object.union(ctx, {"selected_actions": array.concat(ctx.selected_actions, [deploy_role.uses])})

deploy_denials(steps) := denials if {
	denials := deny with input as one(with_job("test", "steps", steps)) with data.context as deploy_ctx
}

refused_for_its_declared_artifacts(steps) if {
	denials := deploy_denials(steps)
	count(denials) > 0
	every msg in denials {
		contains(msg, "scripts/ci/generate-declared.sh")
	}
}

# W123m: #1896's first `Deploy the Workers` read a declared artifact its job never generated.
test_a_deploy_job_without_the_declared_artifacts_is_refused if {
	refused_for_its_declared_artifacts([checkout, deploy_role, deploy_step])
}

test_a_deploy_job_that_generates_them_after_the_deploy_is_refused if {
	refused_for_its_declared_artifacts([checkout, deploy_role, deploy_step, generate_step])
}

test_a_deploy_job_that_generates_them_first_is_accepted if {
	count(deploy_denials([checkout, generate_step, deploy_role, deploy_step])) == 0
}

# SSOT item 8: the account, region and role come from the platform contract through scripts/ci/aws-role.py.
test_a_role_written_into_the_workflow_is_refused if {
	literal := json.patch(deploy_role, [{"op": "replace", "path": "/with/role-to-assume", "value": "arn:aws:iam::999999999999:role/perfectory-ci/perfectory-ci-apply"}])
	count(deploy_denials([checkout, generate_step, literal, deploy_step])) > 0
}

test_a_region_written_into_the_workflow_is_refused if {
	literal := json.patch(deploy_role, [{"op": "replace", "path": "/with/aws-region", "value": "ap-northeast-2"}])
	count(deploy_denials([checkout, generate_step, literal, deploy_step])) > 0
}

test_a_role_with_no_region_is_refused if {
	count(deploy_denials([checkout, generate_step, json.remove(deploy_role, ["/with/aws-region"]), deploy_step])) > 0
}

test_a_job_that_runs_deploy_scripts_with_no_role_is_accepted if {
	accepted(one(with_job("test", "steps", [checkout, {"run": "python3 scripts/deploy/aws-stack.py target --ref HEAD"}])))
}

test_bare_apt_install_is_refused if refused(one(with_job("test", "steps", [{"run": "sudo apt install -y cmake"}])))

test_the_apt_install_script_and_a_comment_naming_apt_are_accepted if {
	accepted(one(with_job("test", "steps", [{"run": "# apt-get once spent 4m07s here\nbash \"$GITHUB_WORKSPACE/scripts/ci/apt-install.sh\" postgresql-client"}])))
}

test_playwright_with_deps_is_refused if {
	refused(one(with_job("test", "steps", [{"run": "pnpm exec playwright install chromium --with-deps"}])))
}

test_playwright_install_deps_is_refused if refused(one(with_job("test", "steps", [{"run": "pnpm exec playwright install-deps chromium"}])))

test_playwright_install_deps_dry_run_is_accepted if {
	accepted(one(with_job("test", "steps", [{"run": "pnpm exec playwright install-deps --dry-run chromium"}])))
}

test_strict_or_is_accepted if accepted(rust_job([rust_setup_step, {"run": "cargo check --workspace || exit 1"}]))

test_secret_reference_is_refused if {
	refused(one(with_job("test", "steps", [{"run": "echo ${{ secrets.TOKEN }}"}])))
}

test_bracket_secret_reference_is_refused if {
	refused(one(with_job("test", "steps", [{"run": "echo ${{ secrets['TOKEN'] }}"}])))
}

test_repository_variable_is_refused if {
	refused(one(with_job("test", "steps", [{"run": "echo ${{ vars.REGION }}"}])))
}

test_oidc_channel_is_refused if {
	refused(one(with_job("test", "steps", [{"run": "curl \"$ACTIONS_ID_TOKEN_REQUEST_URL\""}])))
}

test_the_compiler_cache_endpoint_is_admitted_only_in_its_workflows if {
	step := [{"env": {"KEY": "${{ secrets.SCCACHE_R2_ENDPOINT }}"}, "run": "echo"}]
	accepted(named("foundation-ci.yml", with_job("test", "steps", step)))
	refused(named("other.yml", with_job("test", "steps", step)))
}

# Root ADR-0294 path B (W126e): the retired perfectory-sccache pair is no longer admitted anywhere.
test_the_retired_compiler_cache_pair_is_refused if {
	step := [{"env": {"KEY": "${{ secrets.SCCACHE_R2_ACCESS_KEY_ID }}"}, "run": "echo"}]
	refused(named("foundation-ci.yml", with_job("test", "steps", step)))
}

fill := {
	"true": {"push": {"branches": ["main"]}, "schedule": [{"cron": "0 0 * * *"}]},
	"permissions": {"contents": "read"},
	"jobs": {"rust": {"name": "Fill", "runs-on": "ubuntu-24.04", "environment": "ci-cache-write", "steps": [{"env": {"KEY": "${{ secrets.CI_SCCACHE_ACCESS_KEY_ID }}"}, "run": "echo"}]}},
}

# The fill workflow gates no pull request: push to main and the schedule, by its own name only.
test_the_compiler_cache_fill_runs_after_main_and_nightly_only if {
	accepted(array.concat(one(valid), named("ci-compiler-cache-fill.yml", fill)))
	refused(array.concat(one(valid), named("other.yml", fill)))
	refused(array.concat(one(valid), named("ci-compiler-cache-fill.yml", object.union(fill, {"true": {"push": {"branches": ["feature"]}}}))))
}

test_the_compiler_cache_store_s_pair_is_admitted_in_ci_and_the_release_build_only if {
	step := [{"env": {"KEY": "${{ secrets.CI_SCCACHE_ACCESS_KEY_ID }}", "SECRET": "${{ secrets.CI_SCCACHE_SECRET_ACCESS_KEY }}"}, "run": "echo"}]
	accepted(named("foundation-ci.yml", with_job("test", "steps", step)))
	accepted(named("foundation-release-build.yml", with_job("test", "steps", step)))
	refused(named("other.yml", with_job("test", "steps", step)))
}

test_another_secret_in_foundation_ci_is_refused if {
	step := [{"env": {"KEY": "${{ secrets.CI_SCCACHE_ACCESS_KEY_ID || secrets.OTHER }}"}, "run": "echo"}]
	refused(named("foundation-ci.yml", with_job("test", "steps", step)))
}

# Root ADR-0637: the edge environment's secrets, only in the edge workflow, only in a job that enters cloudflare-prod.
test_edge_secrets_are_admitted_only_in_the_edge_workflow_s_environment_jobs if {
	step := [{"env": {"CLOUDFLARE_API_TOKEN": "${{ secrets.PERFECTORY_CI_EDGE_APPLY_TOKEN }}"}, "run": "echo"}]
	entering := json.patch(with_job("test", "steps", step), [{"op": "add", "path": "/jobs/test/environment", "value": "cloudflare-prod"}])
	accepted(named("cloudflare-apply.yml", entering))
	refused(named("cloudflare-apply.yml", with_job("test", "steps", step)))
	refused(named("aws-apply.yml", entering))
}

test_another_secret_in_the_edge_workflow_is_refused if {
	step := [{"env": {"KEY": "${{ secrets.CI_SCCACHE_ACCESS_KEY_ID }}"}, "run": "echo"}]
	entering := json.patch(with_job("test", "steps", step), [{"op": "add", "path": "/jobs/test/environment", "value": "cloudflare-prod"}])
	refused(named("cloudflare-apply.yml", entering))
}

test_missing_pull_request_is_refused if {
	refused(one(json.patch(valid, [{"op": "remove", "path": "/true/pull_request"}])))
}

test_pull_request_path_filter_is_refused if {
	triggers := {"pull_request": {"branches": ["main"], "paths": ["src/**"]}}
	refused(one(object.union(valid, {"true": triggers})))
}

test_unlisted_conditional_step_is_refused if {
	refused(one(with_job("test", "steps", [{"name": "Gate", "if": "false", "run": "echo"}])))
}

test_listed_conditional_step_is_accepted if {
	accepted(one(with_job("test", "steps", [{"name": "Dump API log on failure", "if": "failure()", "run": "echo"}])))
}

test_unsafe_defaults_are_refused if {
	refused(one(object.union(valid, {"defaults": {"run": {"working-directory": "products/example", "shell": "bash"}}})))
	refused(one(object.union(valid, {"defaults": {"run": {"working-directory": "/tmp"}}})))
}

test_required_step_name_spoof_is_refused if {
	document := json.patch(valid, [
		{"op": "replace", "path": "/jobs/required/name", "value": "Aggregate"},
		{"op": "replace", "path": "/jobs/required/steps/1/name", "value": "required/example"},
	])
	refused(one(document))
}

test_incomplete_terminal_needs_is_refused if refused(one(with_job("required", "needs", ["build"])))

test_unchecked_terminal_result_is_refused if {
	refused(one(json.patch(valid, [{"op": "remove", "path": "/jobs/required/steps/1/env/REQUIRED_RESULT_TEST"}])))
}

test_terminal_extra_step_is_refused if {
	refused(one(with_job("required", "steps", [checkout, terminal_result_step, {"run": "echo"}])))
}

test_terminal_non_root_working_directory_is_refused if {
	refused(one(json.patch(valid, [{"op": "replace", "path": "/jobs/required/steps/1/working-directory", "value": "products"}])))
}

test_terminal_step_condition_is_refused if {
	refused(one(json.patch(valid, [{"op": "add", "path": "/jobs/required/steps/1/if", "value": "${{ always() }}"}])))
}

test_terminal_with_plain_always_in_scoped_workflow_is_refused if {
	scoped := json.patch(valid, [
		{"op": "add", "path": "/jobs/scope", "value": {"name": "Change scope", "runs-on": "ubuntu-24.04", "steps": [{"run": "echo"}]}},
		{"op": "replace", "path": "/jobs/required/needs", "value": ["scope", "build", "test"]},
		{"op": "add", "path": "/jobs/required/steps/1/env/REQUIRED_RESULT_SCOPE", "value": "${{ needs.scope.result }}"},
		{"op": "add", "path": "/jobs/required/steps/1/env/CHANGE_SCOPE_RUN", "value": "${{ needs.scope.outputs.affected }}"},
	])
	refused(one(scoped))
	accepted(one(json.patch(scoped, [{"op": "replace", "path": "/jobs/required/if", "value": scoped_terminal_if}])))
}

test_scope_answer_without_scope_job_is_refused if {
	refused(one(json.patch(valid, [{"op": "add", "path": "/jobs/required/steps/1/env/CHANGE_SCOPE_RUN", "value": "${{ needs.scope.outputs.affected }}"}])))
}

test_single_conditional_required_job_is_refused if {
	single := object.union(valid, {"jobs": {"required": {"name": "required/example", "if": "github.event_name == 'push'", "runs-on": "ubuntu-24.04", "steps": [{"run": "echo"}]}}})
	refused(one(single))
}

test_scheduled_report_has_no_required_context if {
	report := {
		"true": {"schedule": [{"cron": "0 0 * * *"}], "workflow_dispatch": null},
		"permissions": {"contents": "read"},
		"jobs": {"report": {"name": "Report", "runs-on": "ubuntu-24.04", "steps": [{"run": "echo"}]}},
	}
	accepted(array.concat(one(valid), named("report.yml", report)))
	refused(array.concat(one(valid), named("report.yml", json.patch(report, [{"op": "replace", "path": "/jobs/report/name", "value": "required/report"}]))))
}

advisory := {
	"true": {"schedule": [{"cron": "0 0 * * *"}], "workflow_dispatch": null},
	"permissions": {"contents": "read"},
	"jobs": {"issue": {"name": "Issue", "runs-on": "ubuntu-24.04", "permissions": {"contents": "read", "issues": "write"}, "steps": [{"run": "echo"}]}},
}

# W123o: a CI-health report also runs after each release build of main (GitHub runs this repository's schedules about
# once a day).
after_release(document) := json.patch(document, [{"op": "add", "path": "/true/workflow_run", "value": {"workflows": ["foundation-release-build"], "types": ["completed"], "branches": ["main"]}}])

# Root ADR-0554 5, ADR-0570 (2026-11-21): issues are off in this repository; no workflow writes one.
test_no_workflow_writes_issues if {
	refused(array.concat(one(valid), named("dependency-advisories.yml", advisory)))
	refused(array.concat(one(valid), named("main-health.yml", advisory)))
	refused(array.concat(one(valid), named("other.yml", advisory)))
}

audit_events := {
	"true": {"schedule": [{"cron": "40 23 * * *"}], "workflow_dispatch": {"inputs": {"full": {"type": "boolean"}}}},
	"permissions": {"contents": "read"},
	"jobs": {"write": {"name": "Write", "runs-on": "ubuntu-24.04", "environment": "audit-events", "permissions": {"contents": "read", "pull-requests": "read", "actions": "read", "id-token": "write"}, "steps": [{"run": "echo"}]}},
}

# Root ADR-0642 §2: the audit events' writer takes its own role's token in its one job, on its schedule only.
test_the_audit_events_writer_takes_the_token_in_its_one_job_on_its_schedule if {
	accepted(array.concat(one(valid), named("audit-events.yml", audit_events)))
	refused(array.concat(one(valid), named("other.yml", audit_events)))
	refused(array.concat(one(valid), named("audit-events.yml", json.patch(audit_events, [{"op": "add", "path": "/jobs/second", "value": audit_events.jobs.write}]))))
	refused(array.concat(one(valid), named("audit-events.yml", json.patch(audit_events, [{"op": "add", "path": "/true/push", "value": {"branches": ["main"]}}]))))
}

release := {
	"true": {"push": {"branches": ["main"]}, "workflow_dispatch": null},
	"permissions": {"contents": "read"},
	"jobs": {"sign": {"name": "Sign", "runs-on": "ubuntu-24.04", "permissions": {"contents": "read", "id-token": "write", "attestations": "write", "packages": "write"}, "steps": [{"run": "echo"}]}},
}

test_one_signing_job_only_in_the_release_build if {
	accepted(array.concat(one(valid), named("foundation-release-build.yml", release)))
	refused(array.concat(one(valid), named("other.yml", release)))
	refused(array.concat(one(valid), named("foundation-release-build.yml", object.union(release, {"true": {"push": {"branches": ["dev"]}}}))))
	refused(array.concat(one(valid), named("foundation-release-build.yml", json.patch(release, [{"op": "remove", "path": "/jobs/sign/permissions/attestations"}]))))
	refused(array.concat(one(valid), named("foundation-release-build.yml", json.patch(release, [{"op": "add", "path": "/jobs/second", "value": release.jobs.sign}]))))
}

test_the_release_s_named_jobs_sign_together if {
	three := json.patch(release, [{"op": "replace", "path": "/jobs", "value": {"aws-images": release.jobs.sign, "aws-raon": release.jobs.sign, "aws-record": release.jobs.sign}}])
	accepted(array.concat(one(valid), named("foundation-release-build.yml", three)))
	refused(array.concat(one(valid), named("foundation-release-build.yml", json.patch(three, [{"op": "add", "path": "/jobs/build", "value": release.jobs.sign}]))))
}

test_packages_write_without_signing_is_refused if {
	alone := json.patch(release, [{"op": "replace", "path": "/jobs/sign/permissions", "value": {"contents": "read", "packages": "write"}}])
	refused(array.concat(one(valid), named("foundation-release-build.yml", alone)))
}

test_actions_write_only_in_the_two_schedule_only_files if {
	pruner := json.patch(advisory, [{"op": "replace", "path": "/jobs/issue/permissions", "value": {"contents": "read", "actions": "write"}}])
	accepted(array.concat(one(valid), named("ci-cache-budget.yml", pruner)))
	accepted(array.concat(one(valid), named("rerun-runner-failures.yml", pruner)))
	# W136: the re-run also runs after each release build of main.
	accepted(array.concat(one(valid), named("rerun-runner-failures.yml", after_release(pruner))))
	refused(array.concat(one(valid), named("ci-cache-budget.yml", after_release(pruner))))
	refused(array.concat(one(valid), named("other.yml", pruner)))
	refused(array.concat(one(valid), named("ci-cache-budget.yml", object.union(pruner, {"true": {"push": {"branches": ["main"]}}}))))
}

# W123: the CI-health alert jobs take the alarm role's token, by name, in their two schedule-only files only.
test_the_ci_health_alert_jobs_alone_take_the_alarm_role_s_token if {
	alert := json.patch(advisory, [{"op": "replace", "path": "/jobs/issue/permissions", "value": {"contents": "read", "id-token": "write"}}])
	accepted(array.concat(one(valid), named("main-health.yml", after_release(json.patch(alert, [{"op": "move", "from": "/jobs/issue", "path": "/jobs/alert"}])))))
	# W123o: on its cron alone it would run about once a day.
	refused(array.concat(one(valid), named("main-health.yml", json.patch(alert, [{"op": "move", "from": "/jobs/issue", "path": "/jobs/alert"}]))))
	accepted(array.concat(one(valid), named("dependency-advisories.yml", json.patch(alert, [{"op": "move", "from": "/jobs/issue", "path": "/jobs/repository-alert"}]))))
	refused(array.concat(one(valid), named("main-health.yml", after_release(alert))))
	refused(array.concat(one(valid), named("other.yml", json.patch(alert, [{"op": "move", "from": "/jobs/issue", "path": "/jobs/alert"}]))))
	refused(array.concat(one(valid), named("main-health.yml", object.union(json.patch(alert, [{"op": "move", "from": "/jobs/issue", "path": "/jobs/alert"}]), {"true": {"push": {"branches": ["main"]}}}))))
}

# Root ADR-0661 덧붙임 2026-12-18: main-health.yml's `revert` job alone writes contents (and dispatches workflows).
test_only_main_health_s_revert_job_writes_contents if {
	revert := json.patch(advisory, [
		{"op": "replace", "path": "/jobs/issue/permissions", "value": {"contents": "write", "actions": "write"}},
		{"op": "move", "from": "/jobs/issue", "path": "/jobs/revert"},
	])
	accepted(array.concat(one(valid), named("main-health.yml", after_release(revert))))
	refused(array.concat(one(valid), named("main-health.yml", after_release(json.patch(revert, [{"op": "move", "from": "/jobs/revert", "path": "/jobs/watch"}])))))
	refused(array.concat(one(valid), named("other.yml", after_release(revert))))
	refused(array.concat(one(valid), named("main-health.yml", revert)))
	refused(array.concat(one(valid), named("main-health.yml", object.union(after_release(revert), {"true": {"push": {"branches": ["main"]}}}))))
	refused(array.concat(one(valid), named("main-health.yml", after_release(json.patch(revert, [{"op": "add", "path": "/jobs/revert/permissions/pull-requests", "value": "write"}])))))
	# It also runs after the gating workflows' runs on main; the release build stays in the list, and the other files
	# keep exactly the release build.
	after_gating := json.patch(revert, [{"op": "add", "path": "/true/workflow_run", "value": {"workflows": ["foundation-release-build", "Foundation Platform CI"], "types": ["completed"], "branches": ["main"]}}])
	accepted(array.concat(one(valid), named("main-health.yml", after_gating)))
	refused(array.concat(one(valid), named("main-health.yml", json.patch(after_gating, [{"op": "replace", "path": "/true/workflow_run/workflows", "value": ["Foundation Platform CI"]}]))))
	refused(array.concat(one(valid), named("main-health.yml", json.patch(after_gating, [{"op": "add", "path": "/true/workflow_run/types", "value": ["requested"]}]))))
	refused(array.concat(one(valid), named("security-alerts.yml", after_gating)))
}

# W123o: the hourly security alerts read code scanning and Dependabot alerts, and only there; their alert job alone takes
# the alarm role's token.
test_security_alerts_read_the_alerts_and_only_their_alert_job_takes_the_alarm_token if {
	reader := json.patch(advisory, [{"op": "replace", "path": "/jobs/issue/permissions", "value": {"contents": "read", "security-events": "read", "vulnerability-alerts": "read"}}])
	accepted(array.concat(one(valid), named("security-alerts.yml", after_release(reader))))
	refused(array.concat(one(valid), named("security-alerts.yml", reader)))
	refused(array.concat(one(valid), named("other.yml", after_release(reader))))
	refused(array.concat(one(valid), named("security-alerts.yml", object.union(after_release(reader), {"true": {"push": {"branches": ["main"]}}}))))
	alert := json.patch(advisory, [{"op": "replace", "path": "/jobs/issue/permissions", "value": {"contents": "read", "id-token": "write"}}])
	accepted(array.concat(one(valid), named("security-alerts.yml", after_release(json.patch(alert, [{"op": "move", "from": "/jobs/issue", "path": "/jobs/alert"}])))))
	refused(array.concat(one(valid), named("security-alerts.yml", after_release(alert))))
}

test_security_events_write_only_in_the_daily_advisory_scan if {
	scanner := json.patch(advisory, [{"op": "replace", "path": "/jobs/issue/permissions", "value": {"contents": "read", "security-events": "write"}}])
	accepted(array.concat(one(valid), named("dependency-advisories.yml", scanner)))
	refused(array.concat(one(valid), named("other.yml", scanner)))
	refused(array.concat(one(valid), named("dependency-advisories.yml", object.union(scanner, {"true": {"push": {"branches": ["main"]}}}))))
}

# W126f item 7, W126g: CodeQL writes code scanning alerts from its schedule on main, never a push or a pull request,
# and is no required context.
test_codeql_runs_on_main_and_takes_only_security_events if {
	codeql := {
		"true": {"schedule": [{"cron": "0 0 * * *"}], "workflow_dispatch": null},
		"permissions": {"contents": "read"},
		"jobs": {
			"analyze": {"name": "Analyze", "runs-on": "ubuntu-24.04", "permissions": {"contents": "read", "security-events": "write"}, "steps": [{"run": "echo"}]},
		},
	}
	accepted(array.concat(one(valid), named("codeql.yml", codeql)))
	refused(array.concat(one(valid), named("other.yml", codeql)))
	refused(array.concat(one(valid), named("codeql.yml", object.union(codeql, {"true": {"pull_request": null}}))))
	refused(array.concat(one(valid), named("codeql.yml", json.patch(codeql, [{"op": "add", "path": "/true/push", "value": {"branches": ["main"]}}]))))
	refused(array.concat(one(valid), named("codeql.yml", json.patch(codeql, [{"op": "add", "path": "/jobs/analyze/permissions/actions", "value": "read"}]))))
}

test_local_action_is_refused if {
	refused(one(with_job("test", "steps", [{"uses": "./.github/actions/setup"}])))
}

# Root ADR-0155 덧붙임 2026-12-18: a local Action is one of the repository's composite Actions, and the Actions it uses
# are held to the same pins and list as a workflow's.
composite(steps) := {"name": "Setup", "description": "synthetic", "runs": {"using": "composite", "steps": steps}}

with_action(name, action, document) := array.concat(one(document), [{"path": concat("", [".github/actions/", name, "/action.yml"]), "contents": action}])

test_a_composite_action_of_the_repository_is_admitted if {
	accepted(with_action("setup", composite([{"run": "echo", "shell": "bash"}]), with_job("test", "steps", [{"uses": "./.github/actions/setup"}])))
	refused(with_action("other", composite([{"run": "echo", "shell": "bash"}]), with_job("test", "steps", [{"uses": "./.github/actions/setup"}])))
	refused(with_action("setup", {"name": "Setup", "runs": {"using": "node24", "main": "index.js"}}, with_job("test", "steps", [{"uses": "./.github/actions/setup"}])))
}

test_a_composite_action_s_actions_are_held_to_the_list_and_one_pin if {
	refused(with_action("setup", composite([{"uses": "other/tool@3333333333333333333333333333333333333333"}]), with_job("test", "steps", [{"uses": "./.github/actions/setup"}])))
	refused(with_action("setup", composite([{"uses": "example/tool@2222222222222222222222222222222222222222"}]), with_job("test", "steps", [{"uses": "./.github/actions/setup"}])))
	accepted(with_action("setup", composite([{"uses": "example/tool@1111111111111111111111111111111111111111"}]), with_job("test", "steps", [{"uses": "./.github/actions/setup"}])))
}

# Root ADR-0155: cargo runs only after the one Rust setup, which installs and caches Rust for the whole job.
rust_setup_step := {"name": "Set up Rust", "uses": "./.github/actions/rust-setup", "with": {"workspaces": "tools/xtask", "save": "main"}}

rust_job(steps) := with_action("rust-setup", composite([{"run": "bash scripts/ci/rust-setup.sh", "shell": "bash"}]), with_job("test", "steps", steps))

test_cargo_runs_only_after_the_rust_setup if {
	accepted(rust_job([rust_setup_step, {"run": "cargo xtask verify"}]))
	refused(rust_job([{"run": "cargo xtask verify"}, rust_setup_step]))
	refused(rust_job([{"run": "cargo xtask verify"}]))
	refused(rust_job([rust_setup_step, rust_setup_step, {"run": "cargo deny check"}]))
	accepted(rust_job([{"run": "echo cargo-free"}]))
}

test_rust_is_installed_and_cached_only_by_the_setup if {
	refused(rust_job([rust_setup_step, {"run": "rustup toolchain install nightly"}]))
	refused(rust_job([rust_setup_step, {"run": "bash scripts/ci/rust-setup.sh"}]))
	refused(rust_job([rust_setup_step, {"uses": "dtolnay/rust-toolchain@1111111111111111111111111111111111111111"}]))
	refused(rust_job([rust_setup_step, {"uses": "Swatinem/rust-cache@1111111111111111111111111111111111111111"}]))
	refused(rust_job([json.patch(rust_setup_step, [{"op": "replace", "path": "/with/save", "value": "always"}])]))
	accepted(rust_job([json.patch(rust_setup_step, [{"op": "replace", "path": "/with/save", "value": "never"}])]))
}

pinned_job(steps) := with_action("pinned-cache", composite([{"run": "echo", "shell": "bash"}]), with_job("test", "steps", steps))

test_the_pinned_cache_is_named_only_by_its_action if {
	accepted(pinned_job([{"uses": "./.github/actions/pinned-cache", "with": {"mode": "restore"}}]))
	accepted(pinned_job([{"uses": "./.github/actions/pinned-cache", "with": {"mode": "save"}}]))
	refused(pinned_job([{"uses": "./.github/actions/pinned-cache", "with": {"mode": "fill"}}]))
	refused(pinned_job([{"uses": "./.github/actions/pinned-cache"}]))
	accepted(one(with_job("test", "steps", [{"uses": "example/tool@1111111111111111111111111111111111111111", "with": {"path": "~/.cache/other"}}])))
	refused(one(with_job("test", "steps", [{"uses": "example/tool@1111111111111111111111111111111111111111", "with": {"path": "~/.cache/perfectory/pinned"}}])))
}

test_unlisted_third_party_action_is_refused if {
	refused(one(with_job("test", "steps", [{"uses": "other/tool@3333333333333333333333333333333333333333"}])))
}

test_one_action_pinned_twice_is_refused if {
	refused(one(with_job("test", "steps", [{"uses": "actions/checkout@5555555555555555555555555555555555555555"}])))
}

test_allowlisted_action_that_no_workflow_uses_is_refused if {
	unused := object.union(ctx, {"selected_actions": array.concat(ctx.selected_actions, ["unused/tool@4444444444444444444444444444444444444444"])})
	count(deny) > 0 with input as one(valid) with data.context as unused
}

# Root ADR-0627, ADR-0661: the AWS plan takes the plan role's token in its plan job, on a worker branch's push.
aws_plan := object.union(valid, {"true": object.union(valid["true"], {"push": {"branches": ["w/**"]}}), "jobs": object.union(valid.jobs, {"plan": {
	"name": "Plan", "runs-on": "ubuntu-24.04",
	"permissions": {"contents": "read", "id-token": "write"},
	"steps": [{"run": "echo"}],
}, "required": object.union(valid.jobs.required, {"needs": ["build", "test", "plan"], "steps": [checkout, object.union(terminal_result_step, {"env": object.union(terminal_result_step.env, {"REQUIRED_RESULT_PLAN": "${{ needs.plan.result }}"})})]})})})

test_the_aws_plan_takes_a_token_only_in_its_plan_job if {
	accepted(named("aws-plan.yml", aws_plan))
	refused(named("other.yml", aws_plan))
	refused(named("aws-plan.yml", json.patch(aws_plan, [{"op": "add", "path": "/jobs/build/permissions", "value": {"contents": "read", "id-token": "write"}}])))
	refused(named("aws-plan.yml", json.patch(aws_plan, [{"op": "add", "path": "/jobs/plan/permissions/attestations", "value": "write"}])))
	refused(named("aws-plan.yml", json.patch(aws_plan, [{"op": "add", "path": "/jobs/plan/permissions/pull-requests", "value": "write"}])))
}

aws_apply := {
	"true": {"workflow_run": {"workflows": ["foundation-release-build"], "types": ["completed"], "branches": ["main"]}, "workflow_dispatch": null},
	"permissions": {"contents": "read"},
	"jobs": {
		"target": {"name": "Target", "runs-on": "ubuntu-24.04", "steps": [{"run": "echo"}]},
		"platform": {"name": "Apply", "runs-on": "ubuntu-24.04", "environment": "aws-platform-prod",
			"permissions": {"contents": "read", "id-token": "write"}, "steps": [{"run": "echo"}]},
		"lakekeeper-prod": {"name": "Apply prod", "runs-on": "ubuntu-24.04", "environment": "aws-platform-prod",
			"permissions": {"contents": "read", "id-token": "write"}, "steps": [{"run": "echo"}]},
	},
}

test_the_aws_apply_runs_after_the_release_build_only_and_signs_nothing if {
	accepted(array.concat(one(valid), named("aws-apply.yml", aws_apply)))
	refused(array.concat(one(valid), named("other.yml", aws_apply)))
	refused(array.concat(one(valid), named("aws-apply.yml", object.union(aws_apply, {"true": {"workflow_run": {"workflows": ["gongzzang-ci"], "types": ["completed"], "branches": ["main"]}, "workflow_dispatch": null}}))))
	refused(array.concat(one(valid), named("aws-apply.yml", json.patch(aws_apply, [{"op": "remove", "path": "/true/workflow_run/branches"}]))))
	refused(array.concat(one(valid), named("aws-apply.yml", json.patch(aws_apply, [{"op": "add", "path": "/true/pull_request", "value": {"branches": ["main"]}}]))))
	refused(array.concat(one(valid), named("aws-apply.yml", json.patch(aws_apply, [{"op": "add", "path": "/jobs/platform/permissions/attestations", "value": "write"}]))))
	refused(array.concat(one(valid), named("aws-apply.yml", json.patch(aws_apply, [{"op": "add", "path": "/jobs/target/permissions", "value": {"contents": "read", "id-token": "write"}}]))))
}

test_the_aws_conditional_steps_are_admitted_only_with_their_exact_conditions if {
	assume := {"name": "Assume the plan role", "if": "${{ github.event_name == 'push' && startsWith(github.ref, 'refs/heads/w/') }}", "run": "echo"}
	accepted(one(with_job("test", "steps", [assume])))
	refused(one(with_job("test", "steps", [object.union(assume, {"if": "${{ github.event_name == 'pull_request' }}"})])))
	alarm := {"name": "Tell the alarm channel the apply failed", "if": "${{ failure() }}", "run": "echo"}
	accepted(one(with_job("test", "steps", [alarm])))
	refused(one(with_job("test", "steps", [object.union(alarm, {"if": "${{ always() }}"})])))
	# Root ADR-0633: the Lakekeeper canary reads its secret and runs only when prod's plan changes its inputs.
	canary := {"name": "Run the canary", "if": "${{ contains(fromJSON(steps.prod.outputs.changed), 'terraform_data.canary_inputs') }}", "run": "echo"}
	accepted(one(with_job("test", "steps", [canary])))
	refused(one(with_job("test", "steps", [object.union(canary, {"if": "${{ always() }}"})])))
	refused(one(with_job("test", "steps", [object.union(canary, {"if": "${{ steps.prod.outputs.changes == 'true' }}"})])))
	# W128b: Lakekeeper prod applies only when the canary job's plan of it changes anything.
	prod := {"name": "Plan and apply when prod's plan changes", "if": "${{ needs.lakekeeper-canary.outputs.prod_changes == 'true' }}", "run": "echo"}
	accepted(one(with_job("test", "steps", [prod])))
	refused(one(with_job("test", "steps", [object.union(prod, {"if": "${{ always() }}"})])))
}

# W123n: the alert job runs on its verdict whatever its ancestors' result (run 47215116513's skipped green-after-red).
test_a_ci_health_alert_job_that_needs_another_runs_whatever_its_ancestors if {
	token := {"contents": "read", "id-token": "write"}
	decide := {"name": "Decide", "runs-on": "ubuntu-24.04", "permissions": {"contents": "read"}, "steps": [{"run": "echo"}]}
	alert := {"name": "Tell the alarm topic", "runs-on": "ubuntu-24.04", "permissions": token, "needs": ["decide"], "steps": [{"run": "echo"}]}
	gated := object.union(alert, {"if": "${{ !cancelled() && needs.decide.outputs.changed == 'true' }}"})
	ungated := object.union(alert, {"if": "${{ needs.decide.outputs.changed == 'true' }}"})
	accepted(array.concat(one(valid), named("main-health.yml", after_release(with_jobs({"decide": decide, "alert": gated})))))
	refused(array.concat(one(valid), named("main-health.yml", after_release(with_jobs({"decide": decide, "alert": ungated})))))
	refused(array.concat(one(valid), named("dependency-advisories.yml", with_jobs({"decide": decide, "repository-alert": alert}))))
	# Root ADR-0627 덧붙임 2026-12-09 (W133): the nightly ReadOnlyAccess check's alert, on its schedule.
	accepted(array.concat(one(valid), named("read-only-access.yml", with_jobs({"decide": decide, "alert": gated}))))
	refused(array.concat(one(valid), named("read-only-access.yml", with_jobs({"decide": decide, "alert": ungated}))))
}

with_jobs(jobs) := json.patch(advisory, [{"op": "replace", "path": "/jobs", "value": jobs}])

# A scoped workflow (root ADR-0202, ADR-0324): the terminal step carries the scope answer exactly when a `scope` job
# exists, and the terminal job is skipped only when the area is untouched.
scoped_workflow := json.patch(valid, [
	{"op": "add", "path": "/jobs/scope", "value": {"name": "Change scope", "runs-on": "ubuntu-24.04", "steps": [{"run": "echo"}]}},
	{"op": "replace", "path": "/jobs/required/needs", "value": ["scope", "build", "test"]},
	{"op": "add", "path": "/jobs/required/steps/1/env/REQUIRED_RESULT_SCOPE", "value": "${{ needs.scope.result }}"},
	{"op": "add", "path": "/jobs/required/steps/1/env/CHANGE_SCOPE_RUN", "value": "${{ needs.scope.outputs.affected }}"},
	{"op": "replace", "path": "/jobs/required/if", "value": scoped_terminal_if},
])

test_scoped_workflow_is_accepted if accepted(one(scoped_workflow))

test_scoped_terminal_skipped_on_a_failed_scope_is_refused if {
	weaker := "${{ always() && needs.scope.outputs.affected == 'true' }}"
	refused(one(json.patch(scoped_workflow, [{"op": "replace", "path": "/jobs/required/if", "value": weaker}])))
}

test_scope_job_skip_list_is_accepted if {
	accepted(one(json.patch(scoped_workflow, [{"op": "add", "path": "/jobs/required/steps/1/env/CHANGE_SCOPE_SKIPPED", "value": "${{ needs.scope.outputs.skipped }}"}])))
}

test_skip_list_without_scope_job_is_refused if {
	refused(one(json.patch(valid, [{"op": "add", "path": "/jobs/required/steps/1/env/CHANGE_SCOPE_SKIPPED", "value": "${{ needs.scope.outputs.skipped }}"}])))
}

test_forged_skip_list_is_refused if {
	refused(one(json.patch(scoped_workflow, [{"op": "add", "path": "/jobs/required/steps/1/env/CHANGE_SCOPE_SKIPPED", "value": "[]"}])))
}

test_scoped_terminal_without_scope_answer_is_refused if {
	refused(one(json.patch(scoped_workflow, [{"op": "remove", "path": "/jobs/required/steps/1/env/CHANGE_SCOPE_RUN"}])))
}

test_forged_scope_answer_is_refused if {
	refused(one(json.patch(scoped_workflow, [{"op": "replace", "path": "/jobs/required/steps/1/env/CHANGE_SCOPE_RUN", "value": "false"}])))
}

test_terminal_extra_command_is_refused if {
	refused(one(json.patch(valid, [{"op": "replace", "path": "/jobs/required/steps/1/run", "value": "bash scripts/ci/require-successful-needs.sh; echo done"}])))
}

test_terminal_missing_working_directory_is_refused if {
	refused(one(json.patch(valid, [{"op": "remove", "path": "/jobs/required/steps/1/working-directory"}])))
}

test_step_continue_on_error_is_refused if {
	refused(one(with_job("test", "steps", [{"continue-on-error": true, "run": "echo"}])))
}

test_pull_request_types_filter_is_refused if {
	refused(one(object.union(valid, {"true": {"pull_request": {"branches": ["main"], "types": ["opened"]}}})))
}

# The Foundation scope-gate condition is admitted only on the shared setup steps; on any other step it is a silent skip.
test_gate_condition_only_on_the_shared_setup_steps if {
	accepted(one(with_job("test", "steps", [{"name": "Set up Rust", "if": foundation_gate_if, "run": "echo"}])))
	refused(one(with_job("test", "steps", [{"name": "Tool", "if": foundation_gate_if, "run": "echo"}])))
}

# The workspace build is saved only from main (root ADR-0201).
test_the_pnpm_store_is_saved_only_from_main if {
	accepted(one(with_job("test", "steps", [{"name": "Save pnpm store", "if": main_only_if, "run": "echo"}])))
	refused(one(with_job("test", "steps", [{"name": "Save pnpm store", "if": "always()", "run": "echo"}])))
	refused(one(with_job("test", "steps", [{"name": "Tool", "if": main_only_if, "run": "echo"}])))
}

# A report workflow (root ADR-0203) with another trigger is back under the pull request rule.
test_scheduled_report_with_a_push_trigger_is_refused if {
	report := {
		"true": {"schedule": [{"cron": "0 0 * * *"}], "workflow_dispatch": null, "push": {"branches": ["main"]}},
		"permissions": {"contents": "read"},
		"jobs": {"report": {"name": "Report", "runs-on": "ubuntu-24.04", "steps": [{"run": "echo"}]}},
	}
	refused(array.concat(one(valid), named("report.yml", report)))
}

test_a_schedule_only_required_context_is_named_as_the_reason if {
	report := {
		"true": {"schedule": [{"cron": "0 0 * * *"}], "workflow_dispatch": null},
		"permissions": {"contents": "read"},
		"jobs": {"report": {"name": "required/report", "runs-on": "ubuntu-24.04", "steps": [{"run": "echo"}]}},
	}
	denials := deny with input as array.concat(one(valid), named("report.yml", report)) with data.context as ctx
	some msg in denials
	contains(msg, "gates no pull request must not define a required")
}

# Root ADR-0276 §3, §9: the release build's signing job.
test_the_release_build_signing_job_refuses_each_widening if {
	refused(array.concat(one(valid), named("foundation-release-build.yml", json.patch(release, [{"op": "add", "path": "/true/pull_request", "value": {"branches": ["main"]}}]))))
	refused(array.concat(one(valid), named("foundation-release-build.yml", json.patch(release, [{"op": "add", "path": "/permissions/id-token", "value": "write"}]))))
	refused(array.concat(one(valid), named("foundation-release-build.yml", json.patch(release, [{"op": "replace", "path": "/jobs/sign/permissions/contents", "value": "write"}]))))
	refused(array.concat(one(valid), named("foundation-release-build.yml", json.patch(release, [{"op": "replace", "path": "/jobs/sign/name", "value": "required/release"}]))))
}

# Root ADR-0269, ADR-0421: actions: write stays job-level, beside contents: read, in schedule-only files.
test_actions_write_refuses_each_widening if {
	pruner := json.patch(advisory, [{"op": "replace", "path": "/jobs/issue/permissions", "value": {"contents": "read", "actions": "write"}}])
	refused(array.concat(one(valid), named("rerun-runner-failures.yml", json.patch(pruner, [{"op": "add", "path": "/true/push", "value": {"branches": ["main"]}}]))))
	refused(array.concat(one(valid), named("ci-cache-budget.yml", json.patch(pruner, [{"op": "add", "path": "/permissions/actions", "value": "write"}]))))
	refused(array.concat(one(valid), named("ci-cache-budget.yml", json.patch(pruner, [{"op": "replace", "path": "/jobs/issue/permissions/contents", "value": "write"}]))))
}
