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

it("gives the step's answer as it is, asked once", async () => {
  aws.mockResolvedValue(given(300_000));
  upstream.mockResolvedValueOnce(Response.json({ code: "signed_out" }, { status: 401 }));
  expect((await (await web())("http://member.test/a", {})).status).toBe(401);
  expect(upstream).toHaveBeenCalledTimes(1);
});

it("asks nothing of the service when AWS gives no token, says only its kind, and tries AWS again", async () => {
  aws.mockRejectedValueOnce(new TypeError("a synthetic reason"));
  aws.mockResolvedValue(given(300_000));
  const send = await web();
  const failed = await send("http://member.test/a", {}).catch(String);
  expect(failed).toContain("TypeError");
  expect(failed).not.toContain("synthetic");
  expect(upstream).not.toHaveBeenCalled();
  await send("http://member.test/b", {});
  expect(bearers()).toEqual(["Bearer the-role"]);
});
