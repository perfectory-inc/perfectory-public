import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

// The repository's one check workflow, six levels above this file.
const CI_WORKFLOW = resolve(__dirname, "../../../../../../.github/workflows/ci.yml");
// The two-stage test contract moved out of the workflow YAML into the single
// verification SSOT. This test now anchors that invariant to xtask.
const XTASK_MAIN = resolve(__dirname, "../../../../../../tools/xtask/src/main.rs");

const REQUIRED_BUILD_ENV = [
  "GONGZZANG_API_URL",
  "NEXT_PUBLIC_FOUNDATION_PLATFORM_BASE_URL",
  "NAVER_MAPS_CLIENT_ID",
  "ZITADEL_ISSUER",
  "ZITADEL_CLIENT_ID",
  "ZITADEL_ORGANIZATION_ID",
  "ZITADEL_AUDIENCE",
  "ZITADEL_REDIRECT_URI",
  "DATABASE_URL",
  "SESSION_SECRET",
  "INTERNAL_AUTH_SECRET",
] as const;

/** One job's block of the workflow. */
function job(id: string): string {
  const block = readFileSync(CI_WORKFLOW, "utf8").split(/^(?= {2}[a-z-]+:$)/m);
  const found = block.find((text) => text.startsWith(`  ${id}:\n`));
  if (!found) throw new Error(`ci.yml has no job ${id}`);
  return found;
}

describe("frontend workflow ownership", () => {
  it("keeps the production frontend gate in one job", () => {
    const web = job("gongzzang-web");

    expect(readFileSync(CI_WORKFLOW, "utf8").match(/run: pnpm turbo build/g)).toHaveLength(1);
    expect(web).toContain("run: pnpm turbo build");
    for (const variable of REQUIRED_BUILD_ENV) {
      expect(web).toContain(`${variable}:`);
    }
  });
});

describe("Rust test workflow ownership", () => {
  it("runs database integration tests only in the migrated PostGIS job", () => {
    const rust = job("gongzzang");
    const xtaskMain = readFileSync(XTASK_MAIN, "utf8");

    // The Rust job verifies through the single SSOT, never raw cargo
    // test. The two-stage split (exclude gongzzang-persistence from the workspace
    // pass, run its non-DB suite separately) lives in xtask, not the YAML.
    expect(rust).toContain("cargo xtask verify gongzzang");
    expect(rust).not.toMatch(/^\s*-\s+run:\s+cargo test\b/m);

    // The DB-integration lane needs a live PostGIS service, so it must run ONLY
    // in the migrated PostGIS job, never in the Rust one.
    expect(rust).not.toMatch(/--features integration/);
    // That script runs `cargo xtask integration gongzzang postgres`.
    expect(job("gongzzang-db")).toContain("bash scripts/ci/walking-skeleton-e2e.sh");

    // The two-stage contract's SSOT home: xtask marks gongzzang's Postgres lane
    // as feature-gated; the backend-less exclusion is derived from that lane.
    // If someone flips this off, gongzzang-persistence DB tests would run in the
    // workspace pass without a database — this assertion guards that regression.
    expect(xtaskMain).toMatch(
      /slug:\s*"gongzzang"[\s\S]*?gating:\s*LaneGating::Feature\("integration"\)/,
    );
  });
});

describe("frontend workflow Playwright runtime", () => {
  it("does not override the Playwright-owned local callback URL", () => {
    const workflow = job("gongzzang-web");

    expect(workflow).not.toContain("ZITADEL_REDIRECT_URI: http://localhost:3000/api/auth/callback");
    expect(workflow).toContain("Playwright runtime derives the local callback URL");
  });
});
