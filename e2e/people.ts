import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { AxeBuilder } from "@axe-core/playwright";
import { type Browser, type BrowserContextOptions, test as base, expect, type Locator, type Page } from "@playwright/test";

export function setting(name: string): string {
  const value = process.env[name];
  if (!value) throw new Error(`run.sh sets ${name}`);
  return value;
}

/** What a page's security policy refuses is a failure, as members would see it. */
export function watchPolicy(page: Page, refused: string[]): void {
  page.on("console", (message) => {
    // The map's own hosts are not stood in for; the policy lets them, the network does not.
    if (message.type() === "error" && /Content Security Policy/i.test(message.text())) refused.push(message.text());
  });
}

/** A person's own browser. */
export async function person(browser: Browser, refused: string[], options: BrowserContextOptions = {}): Promise<Page> {
  const page = await (await browser.newContext(options)).newPage();
  watchPolicy(page, refused);
  return page;
}

/** What Playwright says when WebKit's network process has died under a page. */
const BROWSER_DIED = "WebKit encountered an internal error";

export const test = base.extend<{ policy: undefined; secondTry: undefined }>({
  // WebKit on Linux sometimes dies as a page is left ("This is a WebKit bug" in its log, on Playwright 1.63 and 1.66
  // alike). Where a config allows a second try, that failure alone gets it; any other fails its second try too.
  secondTry: [
    async ({}, use, info) => {
      const died = join(info.project.outputDir, `${info.testId}.browser-died`);
      if (info.retry > 0 && !existsSync(died)) throw new Error("the first try failed on its own, not by the browser's death");
      await use(undefined);
      if (info.errors.some((error) => error.message?.includes(BROWSER_DIED))) {
        mkdirSync(info.project.outputDir, { recursive: true });
        writeFileSync(died, "");
      }
    },
    { auto: true },
  ],
  policy: [
    async ({ page }, use) => {
      const refused: string[] = [];
      watchPolicy(page, refused);
      await use(undefined);
      expect(refused, "what a page's security policy refused").toEqual([]);
    },
    { auto: true },
  ],
});

/** Opens the site's own sign-in, which fetches its request and comes back asking, fills it, and gives its button. */
export async function signInForm(page: Page, returnTo: string, login: string, password: string): Promise<Locator> {
  await page.goto(`/login?returnTo=${returnTo}`);
  await page.getByLabel("이메일 또는 아이디").fill(login);
  await page.getByLabel("비밀번호", { exact: true }).fill(password);
  return page.getByRole("button", { name: "로그인", exact: true });
}

/** Signs the member in through the site's own screen, which then opens `returnTo`. */
export async function signIn(
  page: Page,
  returnTo: string,
  login = setting("MEMBER_LOGIN"),
  password = setting("PASSWORD"),
): Promise<void> {
  await (await signInForm(page, returnTo, login, password)).click();
  await page.waitForURL((url) => url.pathname === returnTo);
}

/** What the platform answers the member signed in on `page`, asked through the site's own relay as its screens ask. */
export async function call(page: Page, method: string, path: string, sent: { json?: unknown; png?: number[] } = {}) {
  return page.evaluate(
    async ({ method, path, sent }) => {
      const init = {
        method,
        ...(sent.json !== undefined && {
          headers: { "Content-Type": "application/json", "Idempotency-Key": crypto.randomUUID() },
          body: JSON.stringify(sent.json),
        }),
        ...(sent.png && { body: new Blob([new Uint8Array(sent.png)], { type: "image/png" }) }),
      };
      const ask = async () => {
        const answer = await fetch(`/api/platform/v1${path}`, init);
        return { status: answer.status, text: await answer.text() };
      };
      // As the screens do (packages/web-session/again.ts): a container that restarts changes this machine's network, and
      // the browser then cuts what it is asking, a second or two after the restart.
      const { status, text } = await ask().catch(async (cut) => {
        if (sent.json === undefined) throw cut;
        await new Promise((settled) => setTimeout(settled, 300));
        return ask();
      });
      return { status, json: text ? JSON.parse(text) : null };
    },
    { method, path, sent },
  );
}

/** What sticks out of the side of the screen, unless it is in a row that scrolls sideways. */
const outside = () => {
  const width = document.documentElement.clientWidth;
  const scrolls = (inner: Element) => {
    for (let at = inner.parentElement; at; at = at.parentElement)
      if (/auto|scroll/.test(getComputedStyle(at).overflowX) && at.getBoundingClientRect().right <= width + 1) return true;
    return false;
  };
  return [...document.body.querySelectorAll("*")]
    .filter((one) => {
      const { left, right, width: wide } = one.getBoundingClientRect();
      if (wide <= 1 || (left >= -1 && right <= width + 1)) return false;
      return one.checkVisibility({ visibilityProperty: true }) && !one.closest("[inert], [aria-hidden=true]") && !scrolls(one);
    })
    .map((one) => `${one.tagName.toLowerCase()} ${one.textContent?.trim().slice(0, 40)}`);
};

/** A panel on its way in is half see-through and off to one side: what counts is where it stops. */
const still = async () => {
  const ending = document.getAnimations().filter((one) => one.effect?.getComputedTiming().endTime !== Infinity);
  await Promise.allSettled(ending.map((one) => one.finished));
};

/** What every screen owes everyone: axe finds nothing, and nothing is cut off at the side. */
export async function accessible(page: Page): Promise<void> {
  await page.evaluate(still);
  // Moving inside the app, Next can write the new page's title after its first heading shows.
  await expect(page).toHaveTitle(/\S/);
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations).toEqual([]);
  expect(await page.evaluate(outside), "what the side of the screen cuts off").toEqual([]);
}

/**
 * Writes `value` into the staff's sign-in page and sends it. What is written before the page's script is up is not heard,
 * and its button stays off: it is written again until the button is on.
 */
export async function send(page: Page, fields: Locator, value: string): Promise<void> {
  const button = page.locator('button[type="submit"]');
  await fields.first().waitFor();
  await expect(async () => {
    for (const field of await fields.all()) {
      await field.fill("");
      await field.fill(value);
    }
    await expect(button).toBeEnabled({ timeout: 500 });
  }).toPass({ timeout: 20_000 });
  await button.click();
}
