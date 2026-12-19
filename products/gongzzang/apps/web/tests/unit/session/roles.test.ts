import { describe, expect, it } from "vitest";
import { grantedRoles } from "@/lib/oidc";
import { hasAnyRole } from "@/lib/session/roles";

const CLAIM = "urn:zitadel:iam:org:project:roles";

describe("granted roles", () => {
  it("keeps every role in the Zitadel claim, sorted, whatever the key order", () => {
    const a = grantedRoles({ [CLAIM]: { Operator: { o1: "d" }, Admin: { o1: "d" } } });
    const b = grantedRoles({ [CLAIM]: { Admin: { o1: "d" }, Operator: { o1: "d" } } });
    expect(a).toEqual(["Admin", "Operator"]);
    expect(b).toEqual(a);
  });

  it("invents no role when the claim is absent or malformed", () => {
    expect(grantedRoles({})).toEqual([]);
    expect(grantedRoles({ [CLAIM]: null })).toEqual([]);
    expect(grantedRoles({ [CLAIM]: "Admin" })).toEqual([]);
    expect(grantedRoles({ [CLAIM]: ["Admin"] })).toEqual([]);
  });
});

describe("hasAnyRole", () => {
  it("passes when any required role is granted, regardless of which came first", () => {
    expect(hasAnyRole({ roles: ["Admin", "Operator"] }, ["Operator"])).toBe(true);
    expect(hasAnyRole({ roles: ["Operator"] }, ["Admin", "Operator"])).toBe(true);
  });

  it("refuses a session with no matching role, including no role at all", () => {
    expect(hasAnyRole({ roles: ["Operator"] }, ["Admin"])).toBe(false);
    expect(hasAnyRole({ roles: [] }, ["Admin"])).toBe(false);
  });

  it("asks nothing when the policy requires no role", () => {
    expect(hasAnyRole({ roles: [] }, [])).toBe(true);
  });
});
