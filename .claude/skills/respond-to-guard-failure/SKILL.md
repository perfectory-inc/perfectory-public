---
name: respond-to-guard-failure
description: Use when scripts/guard/monorepo-guard.sh (or one of the guards it runs) fails in pre-push or CI — what each failure means, the fix pattern, and what you must not do to make it pass.
---

# Respond to a monorepo guard failure

Run what your commits can break, as CI does: `bash scripts/guard/monorepo-guard.sh --branch` (all: no argument).
Run one: `bash scripts/guard/<name>.sh`.
Each script's header comment documents the real incident it prevents — read it
before "fixing" anything.

## Common failures

The full list is `guards.run` in `tools/ci/change-scope.json`; these are the ones
that fail most often.

### 1. no-subdir-github (now the Opengrep rule `no-workflow-outside-the-root-github-directory`)

- Runs inside `semgrep-rules` (`tools/semgrep/rules/no-subdir-github.yml`).
- Failing means: a `.github/workflows/` exists inside `products/` or
  `platforms/`. GitHub never executes those — on 2026-07-19 all four areas'
  pipelines were silently dead this way.
- Fix: move the workflow into root `.github/workflows/` with a path filter +
  `defaults.run.working-directory: <area>`, then delete the subdir copy.
  (Note: agents must not edit `.github/` workflows without explicit approval.)

### 2. Version pins (`scripts/catalog/sync-technology-versions.py`, in `verify_change.py generated`)

- It writes every copy of a pin in `tools/technology-versions.contract.json` (`.nvmrc`, workflow
  `node-version`, package.json exact pins, `rust-toolchain.toml`, workspace-root `rust-version`, Dockerfile
  `FROM rust:` tags, `cargo_version_requirements`, `requirements*.in`, OpenTofu provider versions). "regenerated,
  commit it" means a copy was edited by hand: change the contract instead, run the script, commit both.
- It refuses what no rewrite fixes: an area-local `rust-toolchain`/`rust-toolchain.toml` (rustup prefers the
  closest file and would shadow the root pin), a member crate stating its own `rust-version` instead of
  `rust-version.workspace = true`, a database or cache image off the runtime matrix, a requirement that is not
  `==`, an OpenTofu provider with an exact version the contract does not list. Fix the file, not the script.

### 3. migration-naming

- Failing means: a file in an area `migrations/` doesn't match
  `YYYYMMDDHHMMSS_<snake_case>.sql` (observed 3 naming schemes
  pre-merge caused sqlx version-ordering chaos).
- Fix: rename to the 14-digit form (see the `add-migration` skill; prefer
  `sqlx migrate add --timestamp`). Renaming an already-applied file
  invalidates local sqlx history — recreate local DBs.
- Also failing means: two migration files anywhere in the tree share a 14-digit
  version (sqlx keys by the number alone; #636 and #633 collided). Fix: move the
  later PR's file to an unused version — check origin/main and every open PR.
- migrations-go-forward-only failing means: the change modifies, renames or deletes a
  migration main already has (a database that applied it refuses the next deploy:
  sqlx VersionMismatch / VersionMissing; 20261223140000 blocked every deploy for hours).
  Fix: restore the file byte for byte from main and put the change in a new migration.
  Allowed: moving one of two files that share a version to a free version (only one was applied).
  The main auto-revert also refuses a commit that touches a migration: it alerts and the
  thread fixes forward.

### 4. unique-package-names

- Failing means: two workspaces declare the same `[package] name` (observed:
  `outbox-publisher`, `normalization-domain` duplicated — blocks workspace
  unification/publishing).
- Fix: rename the generic crate with an `<area>-` prefix (e.g.,
  `foundation-outbox-publisher`), update all dependents and any docs/commands
  that name the old crate.

### 5. public-repository-safety: sibling or workstation paths

- Failing means: a tracked file references pre-merge sibling paths
  (`../<area>-platform` sibling-repo forms) or a workstation absolute path
  (a drive letter followed by a Users or Desktop folder). This used to be the separate
  `no-stale-sibling-paths` guard; the same patterns now live in
  `public-repository-safety.sh` (`external_sibling_bindings`,
  `workstation_bindings`), which scans every tracked file. Observed: gongzzang
  AGENTS.md routed agents to a `../` sibling foundation-platform path, which no
  longer exists.
- Fix: rewrite to monorepo paths (`products/gongzzang`,
  `platforms/<area>-platform`; from inside an area use
  `../../platforms/...`). There is no history exclusion: private history is not
  tracked in the public tree.

### 6. semgrep-rules (e.g. `health-routes-are-healthz-and-readyz`)

- Failing means: a code-pattern rule under `tools/semgrep/rules/` matched; the
  finding names the rule. Each rule file states the incident it prevents. For
  `health-routes-are-healthz-and-readyz`: a service registers `/health`,
  `/health/live`, `/health/ready`, `/ready`, or `/healthz/ready` routes
  (observed 4 styles across 4 areas; probes/monitors must not need per-area
  knowledge). Never add a `nosemgrep` comment to pass; fix the code or change
  the rule (with its fixture) in a reviewed PR.
- Fix: liveness `/healthz`, readiness `/readyz`, metrics `/metrics`;
  dependency-specific diagnostics nest under `/readyz/<dep>`.

### 7. semgrep-rules `workflows-run-cargo-through-xtask` / `scripts-run-cargo-test-through-xtask`

- Failing means: a `.github/workflows/` step runs a raw `cargo clippy`,
  `cargo fmt` or `cargo test`, or a `scripts/` shell script runs a raw
  `cargo test`, outside `cargo xtask` (rule file
  `tools/semgrep/rules/cargo-goes-through-xtask.yml`). That is exactly how the
  flags drifted across areas (clippy `--all-features`/`--locked` mismatches)
  and broke local/CI parity — and how
  identity's `live_provisioning` never ran.
- Fix: replace the raw `cargo fmt`/`cargo clippy`/`cargo test` trio with a
  single `cargo xtask verify <area>` step (run from the repo root, i.e.
  `working-directory: ${{ github.workspace }}` when the job defaults to an
  area). Verification policy is data in `tools/xtask`, never re-hand-rolled
  in YAML.

## Never do this

- Do not push with `--no-verify` / skip hooks to get past a red guard.
- Do not edit the guard script to make your case pass. Guards encode the
  monorepo's decisions; if the guard itself is wrong, that is a decision change (guard
  policy: every guard must answer "what real incident does failing prevent?").
