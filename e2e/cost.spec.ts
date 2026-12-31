import { readFileSync } from "node:fs";
import { setTimeout as wait } from "node:timers/promises";
import type { Browser } from "@playwright/test";
import { setting, test } from "./people.ts";

/** What one opening of a screen costs our containers, whatever it asks for: a new browser each time, as a person's first. */
test("what a screen costs", async ({ browser }) => {
  test.setTimeout(900_000);
  const told = JSON.parse(readFileSync(`${setting("MEASURED")}/groups.json`, "utf8")) as {
    groups: Record<string, string>;
    idle: Record<string, number>;
    listings: string[];
    own: string[];
    talk: string;
  };
  const cookies = JSON.parse(readFileSync(setting("COOKIES"), "utf8"));
  const cpu = () =>
    Object.fromEntries(
      Object.entries(told.groups).map(([name, path]) => [
        name,
        Number(/usage_usec (\d+)/.exec(readFileSync(`${path}/cpu.stat`, "utf8"))?.[1]) / 1000,
      ]),
    );
  const screens: [string, string | null, (nth: number) => string][] = [
    ["첫 화면 (손님)", null, () => "/"],
    ["매물 찾기 (손님)", null, () => "/listings"],
    ["매물 하나 (손님)", null, (nth) => `/listings/${told.listings[nth]}`],
    ["로그인", null, () => "/login"],
    ["매물 찾기", "seller", () => "/listings"],
    ["매물 하나", "seller", (nth) => `/listings/${told.listings[nth + 20]}`],
    ["매물 올리기", "seller", () => "/listings/new"],
    ["내 정보", "seller", () => "/me"],
    ["내 매물", "seller", () => "/me/listings"],
    ["내 매물 하나", "seller", (nth) => `/me/listings/${told.own[nth]}`],
    ["찜", "seller", () => "/me/bookmarks"],
    ["연락", "seller", () => "/me/contact"],
    ["대화", "seller", () => `/me/contact/${told.talk}`],
    ["알림", "seller", () => "/me/notifications"],
  ];
  const TIMES = 4;
  for (const [name, who, path] of screens) {
    const spent: Record<string, number> = {};
    let asked: string[] = [];
    let files = 0;
    for (let nth = 0; nth < TIMES; nth += 1) {
      const context = await (browser as Browser).newContext({ viewport: { width: 1440, height: 900 } });
      if (who) await context.addCookies(cookies[who]);
      const page = await context.newPage();
      asked = [];
      files = 0;
      page.on("request", (request) => {
        const url = new URL(request.url());
        if (url.pathname.startsWith("/_next/static") || url.pathname.startsWith("/fonts")) files += 1;
        else if (!/^(data|blob):/.test(request.url()))
          asked.push(
            `${request.method()} ${url.host === setting("WEB_HOST") ? "" : url.host}${url.pathname}`.replace(
              /[0-9a-f]{8}-[0-9a-f-]{27}/g,
              "{id}",
            ),
          );
      });
      const started = cpu();
      const at = Date.now();
      await page.goto(path(nth));
      await page.waitForLoadState("networkidle").catch(() => undefined);
      await wait(1500);
      const ended = cpu();
      const seconds = (Date.now() - at) / 1000;
      for (const each of Object.keys(started))
        spent[each] = (spent[each] ?? 0) + Math.max(0, (ended[each] ?? 0) - (started[each] ?? 0) - (told.idle[each] ?? 0) * seconds) / TIMES;
      await context.close();
    }
    const counted = new Map<string, number>();
    for (const each of asked) counted.set(each, (counted.get(each) ?? 0) + 1);
    const top = Object.entries(spent)
      .filter(([, ms]) => ms >= 0.5)
      .sort(([, a], [, b]) => b - a)
      .map(([each, ms]) => `${each} ${ms.toFixed(0)}`);
    console.log(`SCREEN ${name}: ${top.join(", ")} ms; ${files} files; ${[...counted].map(([each, count]) => (count > 1 ? `${each} ×${count}` : each)).join(" | ")}`);
  }
});
