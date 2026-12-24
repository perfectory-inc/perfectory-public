import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { describe, expect, it } from "vitest";

// The repository's one check workflow, six levels above this file.
const CI_WORKFLOW = resolve(__dirname, "../../../../../../.github/workflows/ci.yml");
// The two-stage test contract moved out of the workflow YAML into the single
// verification SSOT. This test now anchors that invariant to xtask.

const REQUIRED_BUILD_ENV = [
  "GONGZZANG_API_URL",
  "NAVER_MAPS_CLIENT_ID",
  "ZITADEL_ISSUER",
  "ZITADEL_CLIENT_ID",
  "ZITADEL_ORGANIZATION_ID",
  "ZITADEL_AUDIENCE",
  "ZITADEL_REDIRECT_URI",
  "DATABASE_URL",
  "SESSION_SECRET",
  "INTERNAL_AUTH_SECRET",
  "FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER",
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

    expect(readFileSync(CI_WORKFLOW, "utf8").match(/run: pnpm run build/g)).toHaveLength(1);
    expect(web).toContain("run: pnpm run build");
    for (const variable of REQUIRED_BUILD_ENV) {
      expect(web).toContain(`${variable}:`);
    }
  });
});

describe("Rust test workflow ownership", () => {
  it("runs database integration tests only in the migrated PostGIS job", () => {
    const rust = job("gongzzang");

    // The Rust job verifies through xtask alone. A test that needs a database is #[ignore]d with its
    // lane where it is written, so only the job that provisions one runs it.
    expect(rust).toContain("cargo xtask verify gongzzang");
    expect(rust).not.toMatch(/^\s*-\s+run:\s+cargo test\b/m);
    expect(job("gongzzang-db")).toContain("cargo xtask integration gongzzang postgres");
  });
});
