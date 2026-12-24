// @vitest-environment node

import { NextRequest } from "next/server";
import { describe, expect, it, vi } from "vitest";

const { envMock } = vi.hoisted(() => ({
  envMock: {
    ZITADEL_ISSUER: "https://auth.example.test",
    ZITADEL_CLIENT_ID: "client-1",
    ZITADEL_REDIRECT_URI: "http://localhost:3000/api/auth/callback",
    ZITADEL_ORGANIZATION_ID: "999999999999999901" as string | undefined,
    SESSION_SECRET: "x".repeat(32),
  },
}));

vi.mock("@/lib/env", () => ({ env: envMock }));

vi.mock("@/lib/oidc", async () => {
  const actual = await vi.importActual<typeof import("@/lib/oidc")>("@/lib/oidc");
  return {
    ...actual,
    discoverAs: vi.fn(async (issuer: string) => ({
      issuer,
      authorization_endpoint: `${issuer}/oauth/v2/authorize`,
    })),
  };
});

const { POST } = await import("@/app/api/auth/login/route");
const { discoverAs } = await import("@/lib/oidc");

async function scopeOfLogin(): Promise<string[]> {
  const response = await POST(
    new NextRequest("http://localhost:3000/api/auth/login", {
      method: "POST",
      body: new FormData(),
    }),
  );
  expect(response.status).toBe(302);
  return (new URL(response.headers.get("location") ?? "").searchParams.get("scope") ?? "").split(
    " ",
  );
}

describe("login route", () => {
  it("asks for the members' organization by Zitadel's reserved scope", async () => {
    expect(await scopeOfLogin()).toEqual([
      "openid",
      "profile",
      "email",
      "offline_access",
      "urn:zitadel:iam:org:id:999999999999999901",
    ]);
  });

  it("asks for no organization when none is set (a local Zitadel)", async () => {
    envMock.ZITADEL_ORGANIZATION_ID = undefined;
    expect(await scopeOfLogin()).toEqual(["openid", "profile", "email", "offline_access"]);
  });

  it("goes back to the login page saying so when the login server cannot be reached", async () => {
    vi.mocked(discoverAs).mockRejectedValueOnce(new Error("unreachable"));
    const body = new FormData();
    body.set("returnTo", "/listings/new");

    const response = await POST(
      new NextRequest("http://localhost:3000/api/auth/login", { method: "POST", body }),
    );

    expect(response.status).toBe(303);
    expect(response.headers.get("location")).toBe(
      "/login?error=unavailable&returnTo=%2Flistings%2Fnew",
    );
  });
});
