import { execFileSync } from "node:child_process";
import { expect, type Page } from "@playwright/test";
import { consoleUrl, enterConsole } from "./console.ts";
import { call, setting, signIn, test } from "./people.ts";

// After every other test (playwright.config.ts): it stops the services they use.
// A screen comes back within 30 seconds, at a moment of its own (packages/ui/news.ts): here in the middle of them.
const HALF_WAY = 0.5;

const docker = (...asked: string[]) => execFileSync("docker", asked, { encoding: "utf8" }).split("\n").filter(Boolean);
/** Every copy of `service`, as `also` narrows them. */
const copies = (service: string, ...also: string[]) =>
  docker("ps", "--quiet", "--filter", "label=com.docker.compose.project=e2e", "--filter", `label=com.docker.compose.service=${service}`, ...also);

// The member service that starts knows nothing of what changed before, and the news stops with it. The web has no part in
// the news: that the browser may drop it as this machine's network changes (people.ts) is all a web that starts does to it.
for (const service of ["member-api", "gongzzang-web"]) {
  test(`${service} 가 새로 뜨는 동안의 글은 화면에 한 번씩, 온 차례대로 나온다`, async ({ browser }) => {
    const [seller, buyer] = await Promise.all([1, 2].map(async () => (await browser.newContext()).newPage()));
    await signIn(seller, "/me");
    await signIn(buyer, "/me", setting("MEMBER_LOGIN").replace(/1$/, "3"));
    const [talk] = (await call(buyer, "GET", "/me/conversations")).json.items;
    const cuts = service === "member-api";
    const said = (nth: number) => `${service} 뜨는 동안 ${nth}`;
    const mine = `${service} 뜨는 동안 보낸 글`;

    let opened = 0;
    buyer.on("request", (asked) => {
      if (new URL(asked.url()).pathname.endsWith("/v1/stream")) opened += 1;
    });
    await buyer.goto(`/me/contact/${talk.conversation_id}`);
    const log = buyer.getByRole("log");
    await expect(log.locator(".chat__line").first()).toBeVisible();
    await expect.poll(() => opened).toBe(1);
    await buyer.evaluate((moment) => {
      Math.random = () => moment;
    }, HALF_WAY);

    const both = copies(service);
    docker("restart", "--time", "1", ...both);
    await expect.poll(() => copies(service, "--filter", "health=healthy").length).toBe(both.length);
    const messages = `/me/conversations/${talk.conversation_id}/messages`;
    await expect.poll(async () => (await call(seller, "GET", messages).catch(() => null))?.status).toBe(200);
    for (const nth of [1, 2, 3])
      expect((await call(seller, "POST", messages, { json: { text: said(nth) } })).status).toBe(200);
    const kept = buyer.waitForResponse((answer) => answer.request().method() === "POST" && answer.url().endsWith("/messages"));
    await buyer.getByRole("textbox", { name: "보낼 글" }).fill(mine);
    await buyer.getByRole("button", { name: "보내기", exact: true }).click();
    const pressed = Date.now();
    expect((await kept).status()).toBe(200);
    console.log(`${service}: 뜨는 동안 보낸 글이 ${Date.now() - pressed}ms 에 저장됨`);
    for (const nth of [4, 5])
      expect((await call(seller, "POST", messages, { json: { text: said(nth) } })).status).toBe(200);
    if (cuts) {
      // All that was while the screen heard nothing.
      expect(opened).toBe(1);
      await expect.poll(() => opened, { timeout: 30_000 }).toBe(2);
    }
    const all = [said(1), said(2), said(3), mine, said(4), said(5)];
    const seen = async () =>
      (await log.locator(".chat__line").allInnerTexts()).flatMap((line) => all.filter((text) => line.includes(text)));
    await expect.poll(seen, { timeout: 30_000 }).toEqual(all);
    // Nor does one come a second time with what the screen hears next.
    expect((await call(seller, "POST", messages, { json: { text: `${service} 다 뜬 뒤` } })).status).toBe(200);
    await expect(log.getByText(`${service} 다 뜬 뒤`, { exact: true })).toHaveCount(1);
    expect(await seen()).toEqual(all);
  });
}

// It holds six seconds after it was last heard (packages/ui/typing.ts), and nothing says it again.
test("상대가 치고 있다는 표시는 두 사람이 함께 쳐도 서로에게만 보이고, 끊기거나 창을 닫으면 남지 않는다", async ({ browser }) => {
  const [seller, buyer] = await Promise.all([1, 2].map(async () => (await browser.newContext()).newPage()));
  await signIn(seller, "/me");
  await signIn(buyer, "/me", setting("MEMBER_LOGIN").replace(/1$/, "3"));
  const [talk] = (await call(buyer, "GET", "/me/conversations")).json.items;
  let opened = 0;
  buyer.on("request", (asked) => {
    if (new URL(asked.url()).pathname.endsWith("/v1/stream")) opened += 1;
  });
  const words = (who: Page) => who.getByRole("textbox", { name: "보낼 글" });
  const typing = (who: Page) => who.getByText(/ 입력 중$/);
  const gone = { timeout: 8_000 };
  // One who types says so once in three seconds: they go on until it is seen.
  const types = (who: Page, seenBy: Page) =>
    expect(async () => {
      await words(who).pressSequentially("가");
      await expect(typing(seenBy)).toHaveCount(1, { timeout: 500 });
    }).toPass({ timeout: 20_000 });
  for (const who of [seller, buyer]) {
    const heard = who.waitForResponse((answer) => new URL(answer.url()).pathname.endsWith("/v1/stream"));
    await who.goto(`/me/contact/${talk.conversation_id}`);
    await heard;
    await expect(words(who)).toBeEditable();
  }

  await types(seller, buyer);
  await expect(typing(seller)).toHaveCount(0);
  await types(buyer, seller);
  await types(seller, buyer);
  await expect(typing(seller)).toHaveCount(1);
  // Their message takes its place, and leaves the other's alone.
  await words(seller).fill("치던 글");
  await seller.getByRole("button", { name: "보내기", exact: true }).click();
  await expect(buyer.getByRole("log").getByText("치던 글", { exact: true })).toHaveCount(1);
  await expect(typing(buyer)).toHaveCount(0, { timeout: 1_000 });
  await expect(typing(seller)).toHaveCount(0, gone);

  // The news is cut while they type, and they stop meanwhile.
  await types(seller, buyer);
  await buyer.evaluate((moment) => {
    Math.random = () => moment;
  }, HALF_WAY);
  const before = opened;
  docker("restart", "--time", "1", ...copies("member-api"));
  await expect(typing(buyer)).toHaveCount(0, gone);
  expect(opened, "it went by itself, before the news came back").toBe(before);
  const back = buyer.waitForResponse((answer) => new URL(answer.url()).pathname.endsWith("/v1/stream"));
  expect((await back).status()).toBe(200);
  await expect(typing(buyer)).toHaveCount(0);

  // And whoever closes the window with words unsent leaves nothing behind.
  await types(seller, buyer);
  await seller.close();
  await expect(typing(buyer)).toHaveCount(0, gone);
  await buyer.waitForTimeout(4_000);
  await expect(typing(buyer)).toHaveCount(0);
});

// One conversation of both webs, which share how it is read and written (packages/ui/talk.ts).
test("공짱 두 사람과 더니어 직원이 함께 연 대화에서, 두 번 누르고 끊기고 서비스가 꺼져도 글은 세 화면에 한 번씩 같은 차례로 나온다", async ({ browser }) => {
  const database = (words: string) =>
    docker("exec", "e2e-db-1", "psql", "--no-psqlrc", "--quiet", "--set", "ON_ERROR_STOP=1", "-U", setting("DB_ADMIN"), "-d", "foundation", "-c", words);
  const [seller, buyer, staff] = await Promise.all([1, 2, 3].map(async () => (await browser.newContext()).newPage()));
  await signIn(seller, "/me");
  await signIn(buyer, "/me", setting("MEMBER_LOGIN").replace(/1$/, "3"));
  await staff.goto(`${consoleUrl}/auth/login`);
  await enterConsole(staff, setting("STAFF_LOGIN"), setting("PASSWORD"));
  const [talk] = (await call(buyer, "GET", "/me/conversations")).json.items;
  const servers = copies("member-api");
  // Staff answer in what the brokerage of the newest notice holds: here it is whoever holds this one.
  database(`INSERT INTO member.deal_notice (version, organization_id, recipient_id, fee_percent)
    SELECT (SELECT max(version) + 1 FROM member.deal_notice), holder_organization_id, 'e2e', 0.5 FROM member.conversation WHERE conversation_id = '${talk.conversation_id}'`);
  const everyone = new Map([[seller, "매도자"], [buyer, "손님"], [staff, "직원"]]);
  const heard = new Map<Page, number>();
  const said: string[] = [];
  const again = (who: Page) => who.getByRole("button", { name: "다시 보내기" });

  const write = async (who: Page, what: string) => {
    said.push(`${what} ${everyone.get(who)} ${String(said.length).padStart(2, "0")}`);
    await who.getByRole("textbox", { name: "보낼 글" }).fill(said.at(-1) ?? "");
    await who.getByRole("button", { name: "보내기", exact: true }).dblclick();
  };
  const stored = async () => {
    const page = await call(buyer, "GET", `/me/conversations/${talk.conversation_id}/messages`);
    return page.json.messages.map(({ text }: { text: string }) => text).filter((text: string) => said.includes(text));
  };
  const seenBy = async (who: Page) =>
    (await who.locator(".chat__line").allInnerTexts()).flatMap((line) => said.filter((text) => line.includes(text)));
  /** All that was said is kept once, and stands once on each screen, in the order it is kept. */
  const same = async (what: string) => {
    await expect(async () => {
      // What a container that starts cut as it went is sent again, as whoever wrote it would.
      for (const who of everyone.keys()) while (await again(who).count()) await again(who).first().click();
      const kept = await stored();
      expect([...kept].sort()).toEqual([...said].sort());
      for (const [who, name] of everyone) expect(await seenBy(who), name).toEqual(kept);
    }).toPass({ timeout: 45_000 });
    console.log(`${what}: 글 ${said.length}개가 세 화면에 한 번씩, 같은 차례`);
  };

  try {
    for (const who of everyone.keys()) {
      who.on("response", (answer) => {
        if (new URL(answer.url()).pathname.endsWith("/stream") && answer.ok()) heard.set(who, (heard.get(who) ?? 0) + 1);
      });
      await who.goto(who === staff ? `${consoleUrl}/talks/${talk.conversation_id}` : `/me/contact/${talk.conversation_id}`);
      await expect(who.getByRole("textbox", { name: "보낼 글" })).toBeEditable();
      await expect.poll(() => heard.get(who)).toBeGreaterThan(0);
    }

    for (const who of everyone.keys()) await write(who, "두 번 누름");
    await same("두 번 누름");

    for (const who of everyone.keys()) {
      // It never leaves, and then the answer is lost after it was kept.
      for (const arrives of [false, true]) {
        await who.route("**/messages", async (route) => {
          if (route.request().method() !== "POST") return route.continue();
          if (arrives) await route.fetch();
          return route.abort();
        });
        await write(who, arrives ? "답이 끊김" : "가지 못함");
        if (!arrives) {
          await expect(again(who)).toHaveCount(1);
          expect(await stored()).not.toContain(said.at(-1));
        } else await expect.poll(stored).toContain(said.at(-1));
        await who.unrouteAll({ behavior: "wait" });
        if (!arrives) await again(who).click();
      }
    }
    await same("끊긴 글");

    const before = new Map(heard);
    docker("stop", "--time", "1", ...servers);
    for (const who of everyone.keys()) await write(who, "꺼진 동안");
    for (const who of everyone.keys()) await expect(again(who)).toHaveCount(1);
    docker("start", ...servers);
    await expect.poll(async () => (await call(buyer, "GET", "/me/conversations").catch(() => null))?.status).toBe(200);
    for (const who of everyone.keys()) await write(who, "다시 뜬 직후");
    await same("서비스가 꺼졌다 뜸");
    for (const [who, name] of everyone)
      await expect.poll(() => heard.get(who), { message: `${name}의 신호가 돌아옴`, timeout: 40_000 }).toBeGreaterThan(before.get(who) ?? 0);
    for (const who of everyone.keys()) await write(who, "신호가 돌아온 뒤");
    await same("신호가 돌아온 뒤");
  } finally {
    docker("start", ...servers);
    database("DELETE FROM member.deal_notice WHERE recipient_id = 'e2e'");
  }
});
