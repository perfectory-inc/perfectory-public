import { execFile } from "node:child_process";
import { randomUUID } from "node:crypto";
import { Agent, request as open } from "node:http";
import { promisify } from "node:util";
import { type APIRequestContext, type Browser, expect } from "@playwright/test";
import { consoleUrl, enterConsole } from "./console.ts";
import { send, setting, test } from "./people.ts";

// While members read, write and sign in, every service gets a copy more and then loses its oldest, as ECS stops one: SIGTERM,
// and SIGKILL 30 seconds later (its stopTimeout where a task definition names none).
const STOP_SECONDS = 30;
const KILLED = 137;
const SITE = `https://${setting("WEB_HOST")}`;
const ISSUER = `https://${setting("ISSUER_HOST")}`;

const run = promisify(execFile);
const docker = async (...asked: string[]) => (await run("docker", asked)).stdout.split("\n").filter(Boolean);
/** The copies of `service`, the oldest first. */
const copies = async (service: string) =>
  (await docker("ps", "--quiet", "--filter", "label=com.docker.compose.project=e2e", "--filter", `label=com.docker.compose.service=${service}`)).reverse();
const inspect = async (copy: string, format: string) => (await docker("inspect", "--format", format, copy))[0];
const after = (milliseconds: number) => new Promise((done) => setTimeout(done, milliseconds));

const FORM = "application/x-www-form-urlencoded";
/**
 * What each program listens on, and a request of which one half is sent before it takes no new one and the other after it.
 * `named`: other services ask it by a name whose address they may hold for 10 seconds, so it takes new ones that long.
 */
const SERVICES: Record<string, { port: number; named?: true; half?: { path: string; headers: Record<string, string>; body: string; answers: number[] } }> = {
  "member-api": {
    port: 8080,
    named: true,
    half: {
      path: "/v1/sign-in/options",
      headers: { "content-type": "application/json", authorization: `Bearer ${setting("SECRET")}` },
      body: JSON.stringify({ auth_request: "V2_none" }),
      answers: [403, 404],
    },
  },
  "listing-api": { port: 8080, named: true },
  "gongzzang-web": {
    port: 3000,
    half: {
      path: "/api/auth/sign-in",
      headers: { "content-type": FORM, host: setting("WEB_HOST"), origin: SITE },
      body: "authRequest=V2_none&loginName=&password=",
      answers: [303],
    },
  },
  login: { port: 3000 },
  zitadel: {
    port: 8080,
    half: {
      path: "/oauth/v2/token",
      headers: { "content-type": FORM, host: setting("ISSUER_HOST"), "x-forwarded-proto": "https" },
      body: "grant_type=authorization_code&code=none&client_id=none",
      answers: [400, 401],
    },
  },
};

/** Sends the first half of a request to one copy itself: `finish` sends the rest and gives the answer's status. */
async function halfSent(host: string, port: number, { path, headers, body }: NonNullable<(typeof SERVICES)[string]["half"]>) {
  const asked = open({ host, port, path, method: "POST", headers: { ...headers, "content-length": body.length }, agent: false });
  const answered = new Promise<number>((done, fail) => asked.on("response", (answer) => done(answer.resume().statusCode ?? 0)).on("error", fail));
  answered.catch(() => {}); // looked at in `finish`
  await new Promise((sent) => asked.write(body.slice(0, 10), sent));
  await after(500);
  return {
    finish: () => {
      asked.end(body.slice(10));
      return answered;
    },
  };
}

/** Whether a new connection to a copy is taken. */
const taken = (host: string, port: number) =>
  new Promise<boolean>((done) => {
    open({ host, port, agent: false, timeout: 2_000 }, (answer) => done(Boolean(answer.resume())))
      .on("timeout", () => done(true))
      .on("error", (error: NodeJS.ErrnoException) => done(error.code !== "ECONNREFUSED"))
      .end();
  });

/** Whether a copy ends the connection with its answer, though the caller would keep it. */
const ends = (host: string, port: number) => {
  const agent = new Agent({ keepAlive: true });
  return new Promise<boolean>((done, fail) => {
    open({ host, port, agent }, (answer) => done(answer.resume().headers.connection === "close")).on("error", fail).end();
  }).finally(() => agent.destroy());
};

/** The first half of a sign-in: the login server knows the request, and nobody has said who they are. */
async function begun(browser: Browser) {
  const { request } = await browser.newContext();
  const form = { form: { returnTo: "/me" }, headers: { origin: SITE } };
  const page = await request.post("/api/auth/login", form);
  const authRequest = new URL(page.url()).searchParams.get("authRequest");
  if (!page.ok() || !authRequest) throw new Error(`a sign-in begins with ${page.status()} at ${new URL(page.url()).pathname}`);
  return { request, authRequest };
}

/** The other half, by which the member is in. */
async function signedIn({ request, authRequest }: { request: APIRequestContext; authRequest: string }, login = setting("MEMBER_LOGIN")) {
  const form = { authRequest, loginName: login, password: setting("PASSWORD") };
  const page = await request.post("/api/auth/sign-in", { form, headers: { origin: SITE } });
  const { pathname, searchParams } = new URL(page.url());
  if (!page.ok() || pathname !== "/me") throw new Error(`a sign-in ends with ${page.status()} at ${pathname}: ${searchParams.get("error")}`);
  return request;
}

test("대가 늘고 주는 동안에도 요청은 하나도 실패하지 않고, 보낸 글은 한 번씩만 남고, 로그인하던 사람은 그대로 들어온다", async ({ browser, page }) => {
  const seller = await signedIn(await begun(browser));
  const buyer = await signedIn(await begun(browser), setting("MEMBER_LOGIN").replace(/1$/, "3"));
  const api = "/api/platform/v1";
  const [talk] = (await (await buyer.get(`${api}/me/conversations`)).json()).items;
  const messages = `${api}/me/conversations/${talk.conversation_id}/messages`;
  const before = (await (await buyer.get(`${messages}?limit=1`)).json()).messages.at(-1)?.number ?? 0;

  // Two who are in the middle of signing in: a member at the site's own form, one of the staff at the login server's.
  const midway = await begun(browser);
  await page.goto(`${consoleUrl}/auth/login`);
  await send(page, page.locator('input[name="loginName"]'), setting("STAFF_LOGIN"));
  await page.locator('input[type="password"]').waitFor();

  let over = false;
  const answered: Record<string, number> = {};
  const failed: string[] = [];
  /** Asks over and over until the test says it is over; every answer but a good one is kept. */
  const load = async (what: string, pause: number, ask: () => Promise<{ ok(): boolean; status(): number } | unknown>) => {
    while (!over) {
      try {
        const answer = (await ask()) as { ok?: () => boolean; status(): number };
        if (answer.ok && !answer.ok()) throw new Error(`${answer.status()}`);
        answered[what] = (answered[what] ?? 0) + 1;
      } catch (error) {
        failed.push(`${new Date().toISOString()} ${what}: ${String(error).split("\n")[0]}`);
      }
      await after(pause);
    }
  };
  const said: string[] = [];
  const say = (who: APIRequestContext) => () => {
    const text = `늘고 주는 사이 ${said.length + 1}`;
    said.push(text);
    return who.post(messages, { data: { text }, headers: { origin: SITE, "idempotency-key": randomUUID() } });
  };
  const open = (await browser.newContext()).request;
  const loads = [
    load("글 보내기", 300, say(seller)),
    load("글 보내기", 300, say(buyer)),
    load("글 읽기", 100, () => buyer.get(messages)),
    load("내 정보", 100, () => seller.get(`${api}/me/standing`)),
    load("매물 목록", 50, () => open.get(`https://${setting("API_HOST")}/v1/listings`)),
    load("화면", 100, () => open.get("/login")),
    load("직원 로그인 화면", 200, () => open.get(`${ISSUER}/ui/v2/login/ready`)),
    load("발급자", 100, () => open.get(`${ISSUER}/.well-known/openid-configuration`)),
    load("로그인", 200, async () => signedIn(await begun(browser))),
  ];
  await after(2_000);

  const names = Object.keys(SERVICES);
  const stack = ["compose", "--progress", "quiet", "--project-name", "e2e", "--file", "compose.yml", "--file", `${setting("RUN")}/health.json`];
  const scaled = names.flatMap((name) => ["--scale", `${name}=3`]);
  await docker(...stack, "up", "--detach", "--wait", "--no-recreate", "--no-deps", ...scaled, ...names);
  console.log(`한 대씩 더했다: ${JSON.stringify(answered)}`);

  for (const [name, { port, named, half }] of Object.entries(SERVICES)) {
    const all = await copies(name);
    expect(all, name).toHaveLength(3);
    const [oldest] = all;
    const host = await inspect(oldest, "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}");
    let middle = half && !named ? await halfSent(host, port, half) : undefined;
    expect(await taken(host, port), `${name} 가 신호 앞에서 받는다`).toBe(true);
    const signal = Date.now();
    const stopping = docker("stop", "--time", `${STOP_SECONDS}`, oldest);
    if (named) {
      // Whoever kept a connection makes its next one to a copy that stays, before this one closes them.
      await expect.poll(() => ends(host, port), { message: `${name} 가 답마다 연결을 끝낸다`, timeout: 2_000 }).toBe(true);
      await after(11_000);
      expect(await taken(host, port), `${name} 가 이름이 묵는 동안 받는다`).toBe(true);
      middle = half && (await halfSent(host, port, half));
    }
    if (half && middle) {
      // It takes no new one, and still holds the one it had.
      await expect.poll(() => taken(host, port), { message: `${name} 가 새 요청을 안 받는다`, timeout: 10_000 }).toBe(false);
      await after(1_000);
      expect(half.answers, `${name} 가 하던 것을 끝낸다`).toContain(await middle.finish());
    }
    await stopping;
    const code = Number(await inspect(oldest, "{{.State.ExitCode}}"));
    console.log(`${name}: 신호 뒤 ${Date.now() - signal}ms 에 스스로 끝남(${code})`);
    expect(code, `${name} 가 스스로 끝난다`).not.toBe(KILLED);
    await docker("rm", oldest);
    await after(1_500);
  }

  await signedIn(midway);
  await enterConsole(page, setting("STAFF_LOGIN"), setting("PASSWORD"));
  over = true;
  await Promise.all(loads);
  console.log(`늘고 주는 동안의 답: ${JSON.stringify(answered)}`);
  expect(failed).toEqual([]);
  for (const what of ["글 보내기", "글 읽기", "내 정보", "매물 목록", "화면", "직원 로그인 화면", "발급자", "로그인"]) expect(answered[what], what).toBeGreaterThan(20);

  const kept: string[] = [];
  for (let from = before; ; ) {
    const { messages: more } = await (await buyer.get(`${messages}?after=${from}&limit=50`)).json();
    if (!more.length) break;
    kept.push(...more.map(({ text }: { text: string }) => text));
    from = more.at(-1).number;
  }
  expect(kept.toSorted()).toEqual(said.toSorted());
});
