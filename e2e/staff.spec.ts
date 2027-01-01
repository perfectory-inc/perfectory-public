import { createHash, randomBytes } from "node:crypto";
import { type APIRequestContext, expect, type Page } from "@playwright/test";
import { consoleUrl, enterConsole } from "./console.ts";
import { send, setting, test } from "./people.ts";

const issuer = `https://${setting("ISSUER_HOST")}`;
const callback = `${consoleUrl}/auth/callback`;
const roleClaim = "urn:zitadel:iam:org:project:roles";
/** Told apart from everybody else by the address alone. */
const tag = randomBytes(3).toString("hex");
const colleague = { email: `new.staff.${tag}@example.test`, name: "합성 직원" };

interface StaffAccount {
  user_id: string;
  name: string | null;
  state: "active" | "invited" | "inactive";
  roles: string[];
  revision: string;
  last_admin: boolean;
}

/** The staff plane's own API, as the console's server reaches it. */
async function ask(token: string, method: string, path: string, body?: unknown) {
  const answer = await fetch(`http://127.0.0.1:18082/identity/v1/${path}`, {
    method,
    headers: {
      authorization: `Bearer ${token}`,
      "content-type": "application/json",
      "idempotency-key": crypto.randomUUID(),
    },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  return { status: answer.status, body: await answer.json() };
}

async function everybody(token: string): Promise<StaffAccount[]> {
  const listed = await ask(token, "GET", "staff-accounts");
  expect(listed.status, JSON.stringify(listed.body)).toBe(200);
  return listed.body.items;
}

async function one(token: string, user: string): Promise<StaffAccount> {
  const found = (await everybody(token)).find((account) => account.user_id === user);
  if (!found) throw new Error("the account is not listed");
  return found;
}

async function login(request: APIRequestContext, service: string, body: unknown) {
  return request.post(`${issuer}/zitadel.${service}`, {
    headers: { authorization: `Bearer ${setting("LOGIN_TOKEN")}` },
    data: body,
  });
}

/** The tokens the console would hold for this person, or null when the login server refuses them. */
async function tokensOf(
  request: APIRequestContext,
  loginName: string,
  password: string,
  more = "",
): Promise<{ access_token: string; id_token: string } | null> {
  const verifier = randomBytes(32).toString("base64url");
  const asked = await request.get(`${issuer}/oauth/v2/authorize`, {
    maxRedirects: 0,
    params: {
      client_id: setting("CONSOLE_CLIENT_ID"),
      redirect_uri: callback,
      response_type: "code",
      scope: `openid profile urn:zitadel:iam:org:project:id:${setting("PROJECT_ID")}:aud urn:zitadel:iam:org:id:${setting("STAFF_ORG_ID")} urn:zitadel:iam:user:metadata${more}`,
      code_challenge: createHash("sha256").update(verifier).digest("base64url"),
      code_challenge_method: "S256",
    },
  });
  const authRequestId = new URL(asked.headers().location ?? "", issuer).searchParams.get("authRequest");
  const session = await login(request, "session.v2.SessionService/CreateSession", {
    checks: { user: { loginName }, password: { password } },
  });
  if (!session.ok()) return null;
  const { sessionId, sessionToken } = await session.json();
  const finished = await login(request, "oidc.v2.OIDCService/CreateCallback", {
    authRequestId,
    session: { sessionId, sessionToken },
  });
  if (!finished.ok()) return null;
  const code = new URL((await finished.json()).callbackUrl).searchParams.get("code") ?? "";
  const given = await request.post(`${issuer}/oauth/v2/token`, {
    form: { grant_type: "authorization_code", code, redirect_uri: callback, code_verifier: verifier },
    headers: {
      authorization: `Basic ${Buffer.from(`${setting("CONSOLE_CLIENT_ID")}:${setting("CONSOLE_CLIENT_SECRET")}`).toString("base64")}`,
    },
  });
  return given.ok() ? given.json() : null;
}

async function tokenOf(...asked: Parameters<typeof tokensOf>): Promise<string | null> {
  return (await tokensOf(...asked))?.access_token ?? null;
}

function claims(token: string): Record<string, unknown> {
  return JSON.parse(Buffer.from(token.split(".")[1] ?? "", "base64url").toString());
}

/** Their name as an administrator gave it, in the token the console would hold. */
function nameIn(token: string): string {
  const given = claims(token)["urn:zitadel:iam:user:metadata"] as { staff_name?: string } | undefined;
  return Buffer.from(given?.staff_name ?? "", "base64url").toString();
}

async function choosePassword(page: Page, password: string): Promise<void> {
  const fields = page.locator('input[type="password"]');
  await expect(fields).toHaveCount(2);
  await send(page, fields, password);
  await page.waitForURL((url) => !url.pathname.endsWith("/password/set"));
}

test("관리자가 직원을 들이고, 권한을 바꾸고, 새 비밀번호의 링크를 주고, 내보낸다", async ({ page, request, browser }) => {
  const admin = (await tokenOf(request, setting("STAFF_LOGIN"), setting("PASSWORD"))) ?? "";
  const [first, second] = [0, 1].map(() => `Staff-${randomBytes(10).toString("hex")}!`);
  if (!first || !second) throw new Error("two passwords");
  const owner = claims(admin).sub as string;
  const reason = "흐름 시험";

  await test.step("플랫폼은 접속 표만 받는다", async () => {
    const given = await tokensOf(request, setting("STAFF_LOGIN"), setting("PASSWORD"));
    const opened = async (token = "") => {
      const headers = { authorization: `Bearer ${token}` };
      return (await request.get(`https://${setting("API_HOST")}/v1/staff/terms`, { headers })).status();
    };
    expect([await opened(given?.access_token), await opened(given?.id_token)]).toEqual([200, 401]);
  });

  await test.step("마지막 관리자는 관리자에서 빠지지도 나가지도 않는다", async () => {
    const { revision, last_admin, roles } = await one(admin, owner);
    expect(last_admin).toBe(true);
    expect(roles).toContain("Admin");
    const demoted = await ask(admin, "PUT", `staff-accounts/${owner}/roles`, { roles: [], revision, reason });
    expect([demoted.status, demoted.body.code]).toEqual([409, "last_admin"]);
    const out = await ask(admin, "POST", `staff-accounts/${owner}/deactivate`, { reason });
    expect([out.status, out.body.code]).toEqual([409, "last_admin"]);
  });

  const invitation = { ...colleague, roles: ["Operator"], reason };
  const invited = await ask(admin, "POST", "staff-accounts", invitation);
  expect(invited.status, JSON.stringify(invited.body)).toBe(200);
  const user: string = invited.body.account.user_id;

  await test.step("초대 링크로 스스로 비밀번호를 정하고 들어온다", async () => {
    expect(invited.body.steps).toEqual({ account: "done", console_access: "done", roles: "done" });
    expect(invited.body.account).toMatchObject({ state: "invited", roles: ["Operator"], last_admin: false });
    const again = await ask(admin, "POST", "staff-accounts", invitation);
    expect(again.status).toBe(200);
    expect(again.body.invite_link).not.toBe(invited.body.invite_link);
    await page.goto(again.body.invite_link);
    await page.locator('button[type="submit"]').click();
    await page.locator('a[href*="/password/set"]').click();
    await choosePassword(page, first);
    await expect.poll(async () => (await one(admin, user)).state).toBe("active");
    const twice = await ask(admin, "POST", "staff-accounts", invitation);
    expect([twice.status, twice.body.code]).toEqual([409, "already_active"]);
  });

  let theirs = (await tokenOf(request, colleague.email, first)) ?? "";

  await test.step("토큰에 이름이 있고, 관리자가 아니면 이름만 읽는다", async () => {
    expect(nameIn(theirs)).toBe(colleague.name);
    expect(Object.keys(claims(theirs)[roleClaim] as object)).toEqual(["Operator"]);
    expect((await ask(theirs, "GET", "staff-accounts")).status).toBe(403);
    const names = await ask(theirs, "GET", `staff-names?ids=${user},${owner},999999999999999999`);
    expect(names.status).toBe(200);
    expect(names.body.items).toEqual([{ user_id: user, name: colleague.name }]);
  });

  await test.step("읽은 뒤에 바뀐 권한은 덮어쓰지 않고, 새로 준 권한은 새 표부터 쓰인다", async () => {
    const { revision } = await one(admin, user);
    const roles = ["Admin", "Operator"];
    const raised = await ask(admin, "PUT", `staff-accounts/${user}/roles`, { roles, revision, reason });
    expect(raised.status, JSON.stringify(raised.body)).toBe(200);
    expect(raised.body.roles).toEqual(roles);
    const stale = await ask(admin, "PUT", `staff-accounts/${user}/roles`, { roles: [], revision, reason });
    expect([stale.status, stale.body.code]).toEqual([409, "changed"]);
    // The console renews its token at the next request once the roles are others.
    expect((await ask(theirs, "GET", "staff-accounts")).status).toBe(403);
    theirs = (await tokenOf(request, colleague.email, first)) ?? "";
    expect((await ask(theirs, "GET", "staff-accounts")).status).toBe(200);
  });

  await test.step("이름이 없던 직원에게도 관리자가 이름을 적는다", async () => {
    expect((await one(admin, owner)).name).toBeNull();
    const named = await ask(admin, "PUT", `staff-accounts/${owner}/name`, { name: "합성 관리자", reason });
    expect(named.status, JSON.stringify(named.body)).toBe(200);
    const read = await ask(theirs, "GET", `staff-names?ids=${owner}`);
    expect(read.body.items).toEqual([{ user_id: owner, name: "합성 관리자" }]);
  });

  await test.step("본인이 고친 이름은 토큰에 실리지 않고, 관리자가 고친 이름만 실린다", async () => {
    const own = await tokenOf(request, colleague.email, first, " urn:zitadel:iam:org:project:id:zitadel:aud");
    const change = (method: string, data: unknown) =>
      request.post(`${issuer}/zitadel.user.v2.UserService/${method}`, {
        headers: { authorization: `Bearer ${own}` },
        data,
      });
    const profile = { givenName: "남의", familyName: "이름", displayName: "남의 이름" };
    expect((await change("UpdateUser", { userId: user, human: { profile } })).status()).toBe(200);
    const metadata = [{ key: "staff_name", value: Buffer.from("남의 이름").toString("base64") }];
    expect((await change("SetUserMetadata", { userId: user, metadata })).ok()).toBe(false);
    const nameNow = async () => nameIn((await tokenOf(request, colleague.email, first)) ?? "");
    expect(await nameNow()).toBe(colleague.name);
    expect((await one(admin, user)).name).toBe(colleague.name);
    const renamed = await ask(admin, "PUT", `staff-accounts/${user}/name`, { name: "고친 이름", reason });
    expect(renamed.status, JSON.stringify(renamed.body)).toBe(200);
    expect(renamed.body.name).toBe("고친 이름");
    expect(await nameNow()).toBe("고친 이름");
  });

  const tab = await (await browser.newContext()).newPage();
  /** What the console answers one request of that browser's. */
  const relayed = async () => (await tab.request.get(`${consoleUrl}/api/identity/staff-names?ids=${user}`)).status();
  await test.step("콘솔에 들어온다", async () => {
    await tab.goto(`${consoleUrl}/auth/login`);
    await enterConsole(tab, colleague.email, first);
    expect(await relayed()).toBe(200);
  });

  await test.step("한 사람의 비밀번호는 한 번에 스무 번만 본다 — 본인이 들어오던 브라우저는 그대로 들어온다", async () => {
    const wrong = () =>
      login(request, "session.v2.SessionService/CreateSession", {
        checks: { user: { loginName: colleague.email }, password: { password: `Staff-${randomBytes(10).toString("hex")}!` } },
      });
    const answers = await Promise.all(Array.from({ length: 30 }, async () => (await (await wrong()).json()).code));
    const counted = (code: string) => answers.filter((answer) => answer === code).length;
    expect([counted("invalid_argument"), counted("failed_precondition")], answers.join()).toEqual([20, 10]);
    expect(await tokenOf(request, colleague.email, first)).toBeNull();
    // The login server forgets who was in by this browser, not which one it is.
    await tab.context().clearCookies({ name: "sessions" });
    await tab.goto(`${consoleUrl}/auth/login`);
    await enterConsole(tab, colleague.email, first);
    expect(await relayed()).toBe(200);
  });

  await test.step("비밀번호를 잊으면 링크로 새로 정한다", async () => {
    const setAt = async () => {
      const told = await ask(theirs, "GET", "staff/password");
      expect(told.status, JSON.stringify(told.body)).toBe(200);
      return Date.parse(told.body.changed_at);
    };
    const before = await setAt();
    expect(before).toBeLessThan(Date.now());
    const link = await ask(admin, "POST", `staff-accounts/${user}/password-link`, { reason });
    expect(link.status, JSON.stringify(link.body)).toBe(200);
    const other = await (await browser.newContext()).newPage();
    await other.goto(link.body.link);
    await choosePassword(other, second);
    expect(await tokenOf(request, colleague.email, first)).toBeNull();
    expect(await tokenOf(request, colleague.email, second)).not.toBeNull();
    // What a console session signed in earlier ends by.
    await expect.poll(setAt).toBeGreaterThan(before);
  });

  await test.step("새 비밀번호를 정한 뒤에는, 전에 들어와 있던 브라우저도 비밀번호를 다시 적는다", async () => {
    await tab.goto(`${consoleUrl}/auth/login`);
    // The login server knows the browser and lets nobody in by that alone.
    await tab.getByText(colleague.email).click();
    await enterConsole(tab, colleague.email, second);
    expect(await relayed()).toBe(200);
  });

  await test.step("내보내면 아무 데도 못 들어온다", async () => {
    const out = await ask(admin, "POST", `staff-accounts/${user}/deactivate`, { reason });
    expect(out.status, JSON.stringify(out.body)).toBe(200);
    expect(out.body).toMatchObject({ state: "inactive", roles: [] });
    // The console's very next request, by a session that has hours left.
    expect(await relayed()).toBe(401);
    // Their token still names an administrator; the login server does not.
    expect((await ask(theirs, "GET", "staff-accounts")).status).toBe(403);
    expect(await tokenOf(request, colleague.email, second)).toBeNull();
    const link = await ask(admin, "POST", `staff-accounts/${user}/password-link`, { reason });
    expect([link.status, link.body.code]).toEqual([409, "not_active"]);
    expect((await ask(admin, "GET", `staff-names?ids=${user}`)).body.items).toHaveLength(1);
  });

  await test.step("다시 들이면 이번에 고른 권한만 가진다", async () => {
    const back = await ask(admin, "POST", "staff-accounts", { ...invitation, roles: ["BrokerVerifier"] });
    expect(back.status, JSON.stringify(back.body)).toBe(200);
    expect(back.body).toMatchObject({ invite_link: null, account: { state: "active", roles: ["BrokerVerifier"] } });
    const token = (await tokenOf(request, colleague.email, second)) ?? "";
    expect(Object.keys(claims(token)[roleClaim] as object)).toEqual(["BrokerVerifier"]);
  });
});
