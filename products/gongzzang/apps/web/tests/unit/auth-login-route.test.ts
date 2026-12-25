// @vitest-environment node

import { NextRequest } from "next/server";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { web } from "../web-session";

vi.mock("@perfectory/web-session", async (original) =>
  (await import("../web-session")).mocked(original),
);

const { POST: login } = await import("@/app/api/auth/login/route");
const { GET: callback } = await import("@/app/api/auth/callback/route");

const form = (returnTo: string) => {
  const body = new FormData();
  body.set("returnTo", returnTo);
  return new NextRequest("http://localhost:3000/api/auth/login", { method: "POST", body });
};

beforeEach(() => {
  vi.resetAllMocks();
  vi.spyOn(console, "error").mockImplementation(() => undefined);
});

describe("login route", () => {
  it("sends the browser to the issuer, to come back to a page of ours alone", async () => {
    web.startSignIn.mockResolvedValue({ location: "https://auth.test/a", cookies: ["sign-in=1"] });

    const response = await login(form("/listings/new"));
    await login(form("https://elsewhere.test/"));

    expect(response.status).toBe(302);
    expect(response.headers.get("location")).toBe("https://auth.test/a");
    expect(response.headers.get("set-cookie")).toBe("sign-in=1");
    expect(web.startSignIn.mock.calls).toEqual([
      [{ returnTo: "/listings/new" }],
      [{ returnTo: "/profile" }],
    ]);
  });

  it("goes back to the login page saying so when the login server cannot be reached", async () => {
    web.startSignIn.mockRejectedValue(new Error("unreachable"));

    const response = await login(form("/listings/new"));

    expect(response.status).toBe(303);
    expect(response.headers.get("location")).toBe(
      "/login?error=unavailable&returnTo=%2Flistings%2Fnew",
    );
  });
});

describe("callback route", () => {
  const back = () => callback(new NextRequest("http://localhost:3000/api/auth/callback"));
  const cookies = ["sign-in=", "session=1"];

  it("goes on to where the person was", async () => {
    const session = {} as never;
    web.finishSignIn.mockResolvedValue({
      outcome: "signed-in",
      returnTo: "/listings",
      session,
      cookies,
    });
    const response = await back();
    expect(response.status).toBe(302);
    expect(response.headers.get("location")).toBe("/listings");
    expect(response.headers.getSetCookie()).toEqual(cookies);
  });

  it("starts again, saying why, when nobody was signed in", async () => {
    web.finishSignIn.mockResolvedValueOnce({ outcome: "gone", cookies });
    web.finishSignIn.mockResolvedValueOnce({ outcome: "refused", returnTo: "/listings", cookies });
    const places = [await back(), await back()].map(({ headers }) => headers.get("location"));
    expect(places).toEqual(["/login?error=gone", "/login?error=unavailable&returnTo=%2Flistings"]);
  });
});
