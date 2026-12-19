import assert from "node:assert/strict";
import { test } from "node:test";
import { answer } from "./naver-userinfo.mjs";

const PROFILE = { id: "synthetic-naver-id", email: "member@example.test", name: "Member" };

const naver = (status, body) => {
  const asked = [];
  const send = async (url, init) => {
    asked.push({ url, authorization: init.headers.authorization });
    return Response.json(body, { status });
  };
  return { asked, send };
};

const ask = (headers = { authorization: "Bearer synthetic-token" }, path = "/v1/nid/me", method = "GET") =>
  new Request(`https://naver-userinfo.example.test${path}`, { method, headers });

test("the profile comes back flat, asked with the token as it came", async () => {
  const { asked, send } = naver(200, { resultcode: "00", message: "success", response: PROFILE });
  const response = await answer(ask(), send);
  assert.equal(response.status, 200);
  assert.deepEqual(await response.json(), PROFILE);
  assert.equal(response.headers.get("cache-control"), "no-store");
  assert.deepEqual(asked, [{ url: "https://openapi.naver.com/v1/nid/me", authorization: "Bearer synthetic-token" }]);
});

test("Naver's refusal is passed on as its status, without its body", async () => {
  const { send } = naver(401, { resultcode: "024", message: "Authentication failed" });
  const response = await answer(ask(), send);
  assert.equal(response.status, 401);
  assert.deepEqual(await response.json(), { error: "naver_refused" });
});

test("a 200 that is not a profile is a bad gateway", async () => {
  const { send } = naver(200, { resultcode: "00", response: {} });
  assert.equal((await answer(ask(), send)).status, 502);
});

test("no token, another path or another method asks Naver nothing", async () => {
  const { asked, send } = naver(200, { resultcode: "00", response: PROFILE });
  assert.equal((await answer(ask({}), send)).status, 401);
  assert.equal((await answer(ask(undefined, "/other"), send)).status, 404);
  assert.equal((await answer(ask(undefined, "/v1/nid/me", "POST"), send)).status, 404);
  assert.deepEqual(asked, []);
});

test("Naver out of reach is a bad gateway", async () => {
  const response = await answer(ask(), async () => {
    throw new Error("down");
  });
  assert.equal(response.status, 502);
});
