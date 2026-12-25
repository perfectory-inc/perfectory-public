import { describe, expect, it } from "vitest";
import { hasAnyRole } from "@/lib/session/roles";

const holding = (...roles: string[]) => ({
  claims: {
    "urn:zitadel:iam:org:project:roles": Object.fromEntries(roles.map((r) => [r, { o1: "d" }])),
  },
});

describe("hasAnyRole", () => {
  it("passes when any required role is granted, regardless of which came first", () => {
    expect(hasAnyRole(holding("Admin", "Operator"), ["Operator"])).toBe(true);
    expect(hasAnyRole(holding("Operator"), ["Admin", "Operator"])).toBe(true);
  });

  it("refuses a session with no matching role, including no role at all", () => {
    expect(hasAnyRole(holding("Operator"), ["Admin"])).toBe(false);
    expect(hasAnyRole({ claims: {} }, ["Admin"])).toBe(false);
  });

  it("asks nothing when the policy requires no role", () => {
    expect(hasAnyRole({ claims: {} }, [])).toBe(true);
  });
});
