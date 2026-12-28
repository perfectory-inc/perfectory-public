import { execFileSync } from "node:child_process";
import { expect } from "@playwright/test";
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
