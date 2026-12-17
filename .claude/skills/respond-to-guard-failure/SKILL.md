---
name: respond-to-guard-failure
description: Use when scripts/guard/monorepo-guard.sh (or one of the guards it runs) fails in pre-push or CI — what each failure means, the fix pattern, and what you must not do to make it pass.
---

# Respond to a monorepo guard failure

Run all: `bash scripts/guard/monorepo-guard.sh`.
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

### 2. technology-version-consistency (Rust toolchain part)

- Failing means: root `rust-toolchain.toml`, a workspace-root Cargo.toml
  `rust-version`, or a Dockerfile `FROM rust:` tag differs from `rust_toolchain`
  in `tools/technology-versions.contract.json`; a member crate states its own
  `rust-version` instead of `rust-version.workspace = true`; or an area-local
  `rust-toolchain`/`rust-toolchain.toml` exists (rustup prefers the closest
  file — it would silently shadow the root SSOT).
- Fix: delete area-local toolchain files; make members inherit. A deliberate
  toolchain bump changes `rust_toolchain` in the contract, then the copies the
  guard names (rust-toolchain.toml, workspace roots, Dockerfiles), in ONE commit.
- Also: a Cargo.toml requires a crate listed in `cargo_version_requirements`
  (e.g. `utoipa`) at another version. Fix: use the contract's value; a bump
  changes the contract and every workspace root in ONE commit (root ADR-0256).

### 3. migration-naming

- Failing means: a file in an area `migrations/` doesn't match
  `YYYYMMDDHHMMSS_<snake_case>.sql` (ADR-0001 §7; observed 3 naming schemes
  pre-merge caused sqlx version-ordering chaos).
- Fix: rename to the 14-digit form (see the `add-migration` skill; prefer
  `sqlx migrate add --timestamp`). Renaming an already-applied file
  invalidates local sqlx history — recreate local DBs.
- Also failing means: two migration files anywhere in the tree share a 14-digit
  version (sqlx keys by the number alone; #636 and #633 collided). Fix: move the
  later PR's file to an unused version — check origin/main and every open PR.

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
  dependency-specific diagnostics nest under `/readyz/<dep>` (ADR-0001 §5).

### 7. semgrep-rules `workflows-run-cargo-through-xtask` / `scripts-run-cargo-test-through-xtask`

- Failing means: a `.github/workflows/` step runs a raw `cargo clippy`,
  `cargo fmt` or `cargo test`, or a `scripts/` shell script runs a raw
  `cargo test`, outside `cargo xtask` (rule file
  `tools/semgrep/rules/cargo-goes-through-xtask.yml`). That is exactly how the
  flags drifted across areas (clippy `--all-features`/`--locked` mismatches)
  and broke local/CI parity — the incident behind ADR-0004 — and how
  identity's `live_provisioning` never ran (ADR-0011).
- Fix: replace the raw `cargo fmt`/`cargo clippy`/`cargo test` trio with a
  single `cargo xtask verify <area>` step (run from the repo root, i.e.
  `working-directory: ${{ github.workspace }}` when the job defaults to an
  area). Verification policy is data in `tools/xtask`, never re-hand-rolled
  in YAML.

## Never do this

- Do not push with `--no-verify` / skip hooks to get past a red guard.
- Do not edit the guard script to make your case pass. Guards encode ADR-0001
  decisions; if the guard itself is wrong, that is an ADR change (guard
  policy: every guard must answer "what real incident does failing prevent?").
