import assert from "node:assert/strict";
import test from "node:test";
import worker from "./login-links.mjs";

const open = (path, method = "GET") => worker.fetch(new Request(`https://accounts.example.invalid/ui/login${path}`, { method }));

test("each link Zitadel mails opens the same step on the new page, with its code", async () => {
  const cases = {
    "/user/invite?userID=1&loginname=a%40b&code=X%2B1&orgID=2&authRequestID=": "/ui/v2/login/verify?invite=true&userId=1&code=X%2B1&organization=2",
    "/password/init?userID=1&code=X&orgID=2&authRequestID=": "/ui/v2/login/password/set?userId=1&code=X&organization=2",
    "/mail/verification?userID=1&code=X&orgID=2": "/ui/v2/login/verify?userId=1&code=X&organization=2",
    "/login/passwordless/init?userID=1&orgID=2&codeID=3&code=X": "/ui/v2/login/passkey/set?userId=1&code=X&codeId=3&organization=2",
  };
  for (const [old, now] of Object.entries(cases)) {
    const answer = await open(old);
    assert.equal(answer.status, 302, old);
    assert.equal(answer.headers.get("location"), now);
    assert.equal(answer.headers.get("cache-control"), "no-store");
  }
});

test("every other old page stays closed, and nothing is posted to one", async () => {
  for (const path of ["", "/", "/login", "/loginname", "/password", "/register/org", "/user/invite/", "/constructor", "//example.invalid/user/invite"])
    assert.equal((await open(path)).status, 404, path);
  assert.equal((await open("/user/invite?userID=1&code=X", "POST")).status, 404);
});

test("no query can choose another host or page", async () => {
  const answer = await open("/password/init?userID=1&code=X&organization=9&page=https://example.invalid&orgID=//example.invalid");
  assert.equal(answer.headers.get("location"), "/ui/v2/login/password/set?userId=1&code=X&organization=%2F%2Fexample.invalid");
});
