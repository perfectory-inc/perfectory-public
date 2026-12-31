// @vitest-environment node

import { beforeEach, expect, it, vi } from "vitest";

vi.mock("next/headers", () => ({ headers: async () => new Headers() }));
const aws = vi.fn();
vi.mock("@aws-sdk/client-sts", () => ({
  STSClient: class {
    send = aws;
  },
  GetWebIdentityTokenCommand: class {
    constructor(readonly input: unknown) {}
  },
}));
const upstream = vi.fn<typeof fetch>();
vi.stubEnv("AWS_REGION", "ap-northeast-2");
vi.stubEnv("FOUNDATION_PLATFORM_MEMBER_SIGN_IN_CALLER", "the-old-secret");

const bearers = () =>
  upstream.mock.calls.map(([, init]) => new Headers(init?.headers).get("authorization"));
const given = (lastsMs: number) => ({
  WebIdentityToken: "the-role",
  Expiration: new Date(Date.now() + lastsMs),
});

beforeEach(() => {
  vi.resetModules();
  aws.mockReset();
  upstream.mockReset().mockImplementation(async () => Response.json({}));
  vi.stubGlobal("fetch", upstream);
});

const web = async () => (await import("@/lib/platform/server")).sendAsWeb;

it("shows its role's token, asked for once until it is about to end", async () => {
  aws.mockResolvedValue(given(300_000));
  const send = await web();
  await Promise.all([send("http://member.test/a", {}), send("http://member.test/b", {})]);
  await send("http://member.test/c", {});
  expect(bearers()).toEqual(Array(3).fill("Bearer the-role"));
  expect(aws).toHaveBeenCalledTimes(1);
  expect(aws.mock.calls[0]?.[0].input).toMatchObject({
    Audience: ["member-api"],
    DurationSeconds: 300,
  });
});

it("asks for another when the held one is about to end", async () => {
  aws.mockImplementation(async () => given(30_000));
  const send = await web();
  await send("http://member.test/a", {});
  await send("http://member.test/b", {});
  expect(aws).toHaveBeenCalledTimes(2);
});

it("comes by its secret when the role is not taken, and only then", async () => {
  aws.mockResolvedValue(given(300_000));
  const send = await web();
  upstream.mockResolvedValueOnce(Response.json({ code: "signed_out" }, { status: 401 }));
  expect((await send("http://member.test/a", {})).status).toBe(200);
  expect(bearers()).toEqual(["Bearer the-role", "Bearer the-old-secret"]);
  // What a step itself answers is not asked twice.
  upstream.mockClear();
  upstream.mockResolvedValueOnce(Response.json({ code: "unavailable" }, { status: 503 }));
  expect((await send("http://member.test/b", {})).status).toBe(503);
  expect(upstream).toHaveBeenCalledTimes(1);
});

it("comes by its secret when AWS gives no token, and says nothing of why but its kind", async () => {
  const said = vi.spyOn(console, "warn").mockImplementation(() => undefined);
  aws.mockRejectedValue(new Error("a synthetic reason"));
  await (await web())("http://member.test/a", {});
  expect(bearers()).toEqual(["Bearer the-old-secret"]);
  expect(JSON.stringify(said.mock.calls)).not.toContain("synthetic");
});
