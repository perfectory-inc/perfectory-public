import { readFile } from "node:fs/promises";
import { type AddressInfo, connect, createServer } from "node:net";
import { Pool } from "pg";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import { CLIENT, fakeIssuer, type IdToken, ORG, PERSON, PROJECT, SECRET } from "./fake-issuer";
import { CSRF_HEADER, type Opened, rolesOf, type Settings, webSession } from "./index";
import { hashOf, Store } from "./store";

const ORIGIN = "https://staff.example.test";
const HOURS_12 = 12 * 3600;

const db = new Pool({ connectionString: process.env.DATABASE_URL });
let issuer: Awaited<ReturnType<typeof fakeIssuer>>;

beforeAll(async () => {
  const tables = await readFile(new URL("session.sql", import.meta.url), "utf8");
  // Twice: each deployment applies the same file to the tables that are there.
  await db.query(tables);
  await db.query(tables);
});
afterAll(() => db.end());
beforeEach(async () => {
  await db.query("TRUNCATE open_session, pending_sign_in");
  issuer = await fakeIssuer();
  vi.spyOn(console, "error").mockImplementation(() => {});
});
afterEach(async () => {
  vi.restoreAllMocks();
  await issuer.close();
});

/** The staff console's settings, the stricter of the two webs. */
const web = (changed: Partial<Settings> = {}) =>
  webSession({
    origin: ORIGIN,
    callbackPath: "/api/auth/callback",
    issuer: issuer.base,
    clientId: CLIENT,
    clientSecret: SECRET,
    scope: ["email", "offline_access", `urn:zitadel:iam:org:id:${ORG}`],
    audiences: [PROJECT],
    sameSite: "Lax",
    lifetimeSeconds: HOURS_12,
    askAgainAfterSeconds: HOURS_12,
    confirm: {},
    readEmail: true,
    db,
    ...changed,
  });
type Web = ReturnType<typeof web>;

const cookieValue = (cookies: readonly string[], name: string) =>
  cookies
    .find((cookie) => cookie.startsWith(`${name}=`))
    ?.split(";")[0]
    ?.slice(name.length + 1);

async function begin(staff: Web, askAgain = false) {
  const { location, cookies } = await staff.startSignIn({ returnTo: "/home", askAgain });
  const query = issuer.visit(location);
  const [cookie = ""] = cookies;
  return { query, state: query.get("state") ?? "", cookie, pair: cookie.split(";")[0] ?? "" };
}

const callback = (staff: Web, state: string, pair?: string, browser = "Synthetic/1") =>
  staff.finishSignIn(
    new Request(`${ORIGIN}/api/auth/callback?code=code-ok&state=${state}`, {
      headers: { "user-agent": browser, ...(pair && { cookie: `other=1; ${pair}` }) },
    }),
  );

async function signIn(staff: Web, browser?: string) {
  const { state, pair } = await begin(staff);
  const done = await callback(staff, state, pair, browser);
  if (done.outcome !== "signed-in") throw new Error(done.outcome);
  return { ...done, cookie: cookieValue(done.cookies, "__Host-session") ?? "" };
}

const tokenOf = (opened: Opened) =>
  opened.state === "open" ? opened.session.accessToken : opened.state;

describe("signing in", () => {
  it("leaves for the issuer's own page with a fresh state, nonce and challenge", async () => {
    const { query, cookie } = await begin(web());
    expect(query.get("code_challenge_method")).toBe("S256");
    expect(query.get("scope")).toBe(`openid email offline_access urn:zitadel:iam:org:id:${ORG}`);
    expect(query.get("redirect_uri")).toBe(`${ORIGIN}/api/auth/callback`);
    expect(query.get("max_age")).toBe(String(HOURS_12));
    expect(query.get("nonce")?.length).toBeGreaterThanOrEqual(22);
    expect(query.has("prompt")).toBe(false);
    expect(cookie).toMatch(/^__Host-sign-in=[\w-]{43}; /);
    expect(cookie.split("; ").slice(1)).toEqual([
      "Path=/",
      "HttpOnly",
      "Secure",
      "SameSite=Lax",
      "Max-Age=600",
    ]);
  });

  it("signs the person in, and nothing in the table signs anyone in", async () => {
    issuer.staffName = "Synthetic Steward";
    const { session, returnTo, cookies, cookie } = await signIn(web());
    expect(returnTo).toBe("/home");
    expect(session).toMatchObject({ person: PERSON, email: "steward@example.test" });
    expect(session.claims["urn:zitadel:iam:user:metadata"]).toEqual({
      staff_name: "U3ludGhldGljIFN0ZXdhcmQ",
    });
    expect(cookies[0]).toMatch(/^__Host-sign-in=; Path=\/; .*Max-Age=0$/);
    expect(cookies[1]?.split("; ").slice(1)).toEqual([
      "Path=/",
      "HttpOnly",
      "Secure",
      "SameSite=Lax",
      `Max-Age=${HOURS_12}`,
    ]);
    const { rows } = await db.query("SELECT * FROM open_session");
    expect(rows).toHaveLength(1);
    expect(rows[0].person).toBe(PERSON);
    expect(JSON.stringify(rows)).not.toContain(cookie);
  });

  it("signs nobody in from another browser, and spends the sign-in", async () => {
    const staff = web();
    const other = await begin(staff);
    for (const carried of [undefined, other.pair, "__Host-sign-in=forged"]) {
      const own = await begin(staff);
      const refused = await callback(staff, own.state, carried);
      expect(refused.outcome).toBe("gone");
      expect(cookieValue(refused.cookies, "__Host-session")).toBeUndefined();
      expect((await callback(staff, own.state, own.pair)).outcome).toBe("gone");
    }
    expect((await callback(staff, "forged", other.pair)).outcome).toBe("gone");
  });

  it("tells the browser that began a sign-in, and no other, where it goes back to", async () => {
    const staff = web();
    const { state, pair } = await begin(staff);
    const browser = pair.slice(`${staff.signInCookieName}=`.length);
    expect(await staff.startedFrom(browser)).toBe("/home");
    for (const other of [undefined, "forged"])
      expect(await staff.startedFrom(other)).toBeUndefined();
    await callback(staff, state, pair);
    expect(await staff.startedFrom(browser)).toBeUndefined();
  });

  it("takes a sign-in for ten minutes", async () => {
    const staff = web();
    const { state, pair } = await begin(staff);
    await db.query("UPDATE pending_sign_in SET expires_at = expires_at - interval '601 seconds'");
    expect((await callback(staff, state, pair)).outcome).toBe("gone");
  });

  it.each<IdToken>([
    "other-nonce",
    "stranger-key",
    "foreign-audience",
    "expired",
    "missing",
    "other-access-token",
  ])("signs nobody in on an ID token that does not hold: %s", async (kind) => {
    issuer.kind = kind;
    const staff = web();
    const { state, pair } = await begin(staff);
    const refused = await callback(staff, state, pair);
    expect(refused).toMatchObject({ outcome: "refused", returnTo: "/home" });
    expect(refused.cookies).toHaveLength(1);
    // The library hangs the whole answer on its errors.
    const logged = JSON.stringify(vi.mocked(console.error).mock.calls);
    expect(logged).not.toContain(issuer.access);
    expect(logged).not.toContain(issuer.refresh);
  });

  it("asks again, once, whoever gave their credentials long ago", async () => {
    issuer.kind = "stale";
    const staff = web();
    const first = await begin(staff);
    expect((await callback(staff, first.state, first.pair)).outcome).toBe("ask-again");
    const again = await begin(staff, true);
    expect(again.query.get("prompt")).toBe("login");
    expect((await callback(staff, again.state, again.pair)).outcome).toBe("refused");
    issuer.kind = "genuine";
    const asked = await begin(staff, true);
    expect((await callback(staff, asked.state, asked.pair)).outcome).toBe("signed-in");
  });
});

describe("a session", () => {
  it("is nobody's without its cookie", async () => {
    const staff = web();
    for (const cookie of [undefined, "", "forged"]) {
      expect(await staff.open(cookie)).toEqual({ state: "signed-out" });
      expect(await staff.read(cookie)).toBeNull();
    }
  });

  it("lives as long from its sign-in whether it is used or not", async () => {
    const staff = web();
    const { cookie, session } = await signIn(staff);
    const left = (session.endsAt.getTime() - Date.now()) / 1000;
    expect(Math.abs(left - HOURS_12)).toBeLessThan(10);
    // Eleven hours unused, and its access token long out.
    await db.query("UPDATE open_session SET expires_at = expires_at - interval '11 hours'");
    issuer.lifetime = 0;
    const later = await staff.open(cookie, session.accessToken);
    expect(later.state).toBe("open");
    if (later.state === "open")
      expect(later.session.endsAt.getTime()).toBe(session.endsAt.getTime() - 11 * 3600_000);
    await db.query("UPDATE open_session SET expires_at = expires_at - interval '61 minutes'");
    expect((await staff.open(cookie)).state).toBe("signed-out");
    expect(await staff.read(cookie)).toBeNull();
    await staff.sweep();
    expect((await db.query("SELECT 1 FROM open_session")).rowCount).toBe(0);
  });

  it("renews an ended token once for requests that come at once", async () => {
    issuer.lifetime = 0;
    const staff = web();
    const { cookie, session } = await signIn(staff);
    // Long enough that all three have asked for the session before the first has its answer.
    issuer.pause = () => new Promise((done) => setTimeout(done, 300));
    const opened = await Promise.all([1, 2, 3].map(() => staff.open(cookie)));
    expect(new Set(opened.map(tokenOf))).toEqual(new Set([issuer.access]));
    expect(issuer.access).not.toBe(session.accessToken);
    expect(issuer.asks).toBe(1);
  });

  it("takes no tokens in the place of newer ones", async () => {
    const { cookie } = await signIn(web());
    const store = new Store(db);
    const row = await store.get(hashOf(cookie));
    if (!row) throw new Error("no session");
    const first = await store.renew(row, { ...row.held, accessToken: "first" });
    expect(first?.held).toMatchObject({ accessToken: "first", csrf: row.held.csrf });
    expect(await store.renew(row, { ...row.held, accessToken: "second" })).toBeNull();
    expect((await store.get(row.id))?.held.accessToken).toBe("first");
  });

  it("renews a token a service refused though it has time left", async () => {
    const staff = web();
    const { cookie, session } = await signIn(staff);
    expect(tokenOf(await staff.open(cookie))).toBe(session.accessToken);
    expect(tokenOf(await staff.open(cookie, session.accessToken))).toBe(issuer.access);
    expect(issuer.asks).toBe(1);
    // Another request refused with the same token finds the one that replaced it.
    expect(tokenOf(await staff.open(cookie, session.accessToken))).toBe(issuer.access);
    expect(issuer.asks).toBe(1);
  });

  it("stays when the issuer cannot answer", async () => {
    issuer.lifetime = 0;
    const staff = web();
    const { cookie } = await signIn(staff);
    for (const refusal of [
      [500, "server_error"],
      [400, "temporarily_unavailable"],
      [429, "slow_down"],
      [401, "invalid_client"],
    ] as [number, string][]) {
      issuer.refusal = refusal;
      expect((await staff.open(cookie)).state).toBe("unavailable");
    }
    issuer.refusal = null;
    expect((await staff.open(cookie)).state).toBe("open");
  });

  it("keeps its refresh token while the issuer's keys cannot be read", async () => {
    issuer.lifetime = 0;
    const { cookie } = await signIn(web());
    // Another process of the same web, which has read no keys yet.
    const staff = web();
    issuer.keysDown = true;
    expect((await staff.open(cookie)).state).toBe("unavailable");
    expect(issuer.asks).toBe(0);
    issuer.keysDown = false;
    expect((await staff.open(cookie)).state).toBe("open");
  });

  it("ends when the issuer refuses its refresh token", async () => {
    issuer.lifetime = 0;
    const staff = web();
    const { cookie } = await signIn(staff);
    issuer.refusal = [400, "invalid_request"];
    expect((await staff.open(cookie)).state).toBe("signed-out");
    // Gone, not only refused once.
    issuer.refusal = null;
    expect((await staff.open(cookie)).state).toBe("signed-out");
  });

  it("is over at the next request once its account is turned off", async () => {
    const staff = web();
    const { cookie } = await signIn(staff);
    issuer.off = true;
    expect((await staff.open(cookie)).state).toBe("signed-out");
    issuer.off = false;
    expect((await staff.open(cookie)).state).toBe("signed-out");
  });

  it("carries a token without a role from the request after it was taken away", async () => {
    issuer.roles = ["Admin", "Operator"];
    const staff = web();
    const { cookie, session } = await signIn(staff);
    expect(rolesOf(session.claims)).toEqual(["Admin", "Operator"]);
    issuer.roles = ["Operator"];
    const after = await staff.open(cookie);
    expect(after.state === "open" && rolesOf(after.session.claims)).toEqual(["Operator"]);
    // With none left nothing is opened, and the person stays signed in.
    issuer.roles = [];
    expect((await staff.open(cookie)).state).toBe("no-role");
    expect(await staff.read(cookie)).not.toBeNull();
  });

  it("asks at the issuer's private name in the issuer's own", async () => {
    const { port, host } = new URL(issuer.base);
    const staff = web({ confirm: { address: `http://localhost:${port}` } });
    const { cookie, session } = await signIn(staff);
    expect(tokenOf(await staff.open(cookie))).toBe(session.accessToken);
    expect(issuer.asked).toEqual([host]);
    const nobody = web({ confirm: { address: "http://localhost:9" } });
    expect((await nobody.open(cookie)).state).toBe("unavailable");
  });

  it("keeps no connection to the issuer's private name between two questions", async () => {
    let connections = 0;
    const between = createServer((asking) => {
      connections += 1;
      asking.pipe(connect(Number(new URL(issuer.base).port), "127.0.0.1")).pipe(asking);
    });
    await new Promise<void>((done) => between.listen(0, "127.0.0.1", done));
    const { port } = between.address() as AddressInfo;
    const staff = web({ confirm: { address: `http://127.0.0.1:${port}` } });
    const { cookie } = await signIn(staff);
    for (let asked = 0; asked < 3; asked++) expect((await staff.open(cookie)).state).toBe("open");
    between.close();
    expect(connections).toBe(3);
  });

  it("does not ask the issuer when the web did not say to", async () => {
    const members = webSession({
      origin: ORIGIN,
      callbackPath: "/api/auth/callback",
      issuer: issuer.base,
      clientId: CLIENT,
      scope: ["offline_access"],
      audiences: [PROJECT],
      sameSite: "Strict",
      lifetimeSeconds: 30 * 24 * 3600,
      db,
    });
    issuer.publicClient = true;
    issuer.roles = [];
    issuer.kind = "stale";
    const { state, pair, query } = await begin(members);
    expect(query.has("max_age")).toBe(false);
    const done = await callback(members, state, pair);
    if (done.outcome !== "signed-in") throw new Error(done.outcome);
    expect(done.session.email).toBeNull();
    expect(done.cookies[1]).toContain("SameSite=Strict");
    expect((await members.open(cookieValue(done.cookies, "__Host-session"))).state).toBe("open");
    expect(
      (await members.open(cookieValue(done.cookies, "__Host-session"), issuer.access)).state,
    ).toBe("open");
    expect(issuer.asks).toBe(1);
    expect(issuer.asked).toEqual([]);
    expect(await members.endAll(PERSON)).toBe(1);
    expect(issuer.revoked).toEqual([issuer.refresh]);
  });
});

describe("a password changed", () => {
  // The credentials were given an hour before this web signed the person in.
  const given = Math.floor(Date.now() / 1000) - 3600;

  it("asks for the credentials again when they were given before it", async () => {
    issuer.authTime = given;
    let changed = new Date((given + 1) * 1000);
    const staff = web({ passwordChangedAt: async () => changed });
    const first = await begin(staff);
    const older = await callback(staff, first.state, first.pair);
    expect(older).toMatchObject({ outcome: "ask-again", returnTo: "/home" });
    expect(older.cookies).toHaveLength(1);
    expect(issuer.revoked).toEqual([issuer.refresh]);
    const again = await begin(staff, true);
    expect((await callback(staff, again.state, again.pair)).outcome).toBe("refused");
    // The same second, of which `auth_time` keeps no fraction.
    changed = new Date(given * 1000 + 999);
    expect((await signIn(staff)).outcome).toBe("signed-in");
  });

  it("signs nobody in when nobody can say", async () => {
    const staff = web({
      passwordChangedAt: async () => {
        throw new Error("no answer");
      },
    });
    const { state, pair } = await begin(staff);
    expect((await callback(staff, state, pair)).outcome).toBe("refused");
    expect(issuer.revoked).toEqual([issuer.refresh]);
    expect((await db.query("SELECT 1 FROM open_session")).rowCount).toBe(0);
  });

  it("ends the session of older credentials when its tokens are renewed, and no newer one", async () => {
    issuer.authTime = given;
    let changed: Date | null = null;
    const staff = web({ passwordChangedAt: async () => changed });
    const { cookie, session } = await signIn(staff);
    changed = new Date(given * 1000 + 999);
    expect((await staff.open(cookie, session.accessToken)).state).toBe("open");
    // Before the sign-in, after the credentials.
    changed = new Date((given + 60) * 1000);
    expect((await staff.open(cookie)).state).toBe("open");
    expect((await staff.open(cookie, issuer.access)).state).toBe("signed-out");
    expect(issuer.revoked).toContain(issuer.refresh);
  });

  it("keeps the session and opens nothing when nobody can say", async () => {
    issuer.lifetime = 0;
    let fails = false;
    const asked: string[] = [];
    const staff = web({
      passwordChangedAt: async (accessToken) => {
        asked.push(accessToken);
        if (fails) throw new Error("no answer");
        return null;
      },
    });
    const { cookie } = await signIn(staff);
    asked.length = 0;
    fails = true;
    expect((await staff.open(cookie)).state).toBe("unavailable");
    // Asked with the token just renewed, which is kept: the one it replaced works no more.
    expect(asked).toEqual([issuer.access]);
    expect((await staff.open(cookie)).state).toBe("unavailable");
    fails = false;
    expect((await staff.open(cookie)).state).toBe("open");
    expect(asked).toHaveLength(3);
    expect((await staff.open(cookie)).state).toBe("open");
    expect(asked).toHaveLength(3);
  });
});

describe("signing out", () => {
  it("ends the session here and at the issuer", async () => {
    const staff = web();
    const { cookie } = await signIn(staff);
    const { session, location, cookies } = await staff.end(cookie);
    expect(session?.person).toBe(PERSON);
    expect(location).toBeNull();
    expect(issuer.ended).toEqual([PERSON]);
    expect(cookies[0]).toMatch(/^__Host-session=; Path=\/; .*Max-Age=0$/);
    expect(issuer.revoked).toEqual([issuer.refresh]);
    expect((await staff.open(cookie)).state).toBe("signed-out");
    expect(await staff.end(cookie)).toMatchObject({ session: null, location: null, cookies });
  });

  it("leaves the issuer's session to its own page when it did not end, and names no token there", async () => {
    const staff = web();
    const { cookie } = await signIn(staff);
    issuer.asksWhich = true;
    const at = new URL((await staff.end(cookie)).location ?? "");
    expect(at.origin + at.pathname).toBe(`${issuer.base}/oidc/v1/end_session`);
    expect(Object.fromEntries(at.searchParams)).toEqual({
      client_id: CLIENT,
      post_logout_redirect_uri: `${ORIGIN}/`,
    });
    expect((await staff.open(cookie)).state).toBe("signed-out");
  });

  it("is not undone by a renewal under way", async () => {
    issuer.lifetime = 0;
    const staff = web();
    const { cookie } = await signIn(staff);
    issuer.pause = async () => {
      issuer.pause = null;
      await staff.end(cookie);
    };
    expect((await staff.open(cookie)).state).toBe("signed-out");
    expect((await staff.open(cookie)).state).toBe("signed-out");
    // What was minted meanwhile ends too.
    expect(issuer.revoked).toContain(issuer.refresh);
  });

  it("ends every session of one person", async () => {
    const staff = web();
    const first = await signIn(staff);
    const second = await signIn(staff);
    expect(await staff.endAll("999990000000000043")).toBe(0);
    expect(await staff.endAll(PERSON)).toBe(2);
    for (const { cookie } of [first, second])
      expect((await staff.open(cookie)).state).toBe("signed-out");
    expect(issuer.revoked).toHaveLength(2);
  });
});

describe("where a person is signed in", () => {
  it("names each browser and when it was last used, and ends one of the person's own", async () => {
    const staff = web();
    const desk = await signIn(staff, "Desk/2");
    const phone = await signIn(staff, "Phone/1");
    await db.query("UPDATE open_session SET used_at = used_at - interval '2 days'");
    // A renewal says it is in use.
    await staff.open(phone.cookie, phone.session.accessToken);
    const seen = await staff.browsers(desk.cookie, PERSON);
    expect(seen.map(({ browser, here }) => [browser, here])).toEqual([
      ["Phone/1", false],
      ["Desk/2", true],
    ]);
    const days = seen.map(({ usedAt }) => Math.round((Date.now() - usedAt.getTime()) / 86_400_000));
    expect(days).toEqual([0, 2]);
    expect(await staff.browsers(desk.cookie, "999990000000000043")).toEqual([]);

    const id = seen[0]?.id ?? "";
    expect(await staff.endOne("999990000000000043", id)).toBe(false);
    expect(await staff.read(phone.cookie)).not.toBeNull();
    expect(await staff.endOne(PERSON, id)).toBe(true);
    expect(await staff.endOne(PERSON, id)).toBe(false);
    expect(await staff.read(phone.cookie)).toBeNull();
    expect(await staff.read(desk.cookie)).not.toBeNull();
    expect(issuer.revoked).toHaveLength(1);
  });
});

describe("a write", () => {
  it("is this web's own from its origin with the session's value alone", async () => {
    const staff = web();
    const { session } = await signIn(staff);
    const own = (headers: Record<string, string>) =>
      staff.isOwnWrite(new Request(`${ORIGIN}/x`, { method: "POST", headers }), session);
    expect(own({ [CSRF_HEADER]: session.csrf, origin: ORIGIN })).toBe(true);
    expect(own({ [CSRF_HEADER]: session.csrf })).toBe(true);
    expect(own({ [CSRF_HEADER]: session.csrf, origin: "https://other.example.test" })).toBe(false);
    expect(own({ [CSRF_HEADER]: "wrong", origin: ORIGIN })).toBe(false);
    expect(own({ origin: ORIGIN })).toBe(false);
  });
});
