import { AxeBuilder } from "@axe-core/playwright";
import { test as base, expect, type Page } from "@playwright/test";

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

export const test = base.extend<{ policy: undefined }>({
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

/** Signs the member in through the site's own screen, which then opens `returnTo`. */
export async function signIn(
  page: Page,
  returnTo: string,
  login = setting("MEMBER_LOGIN"),
  password = setting("PASSWORD"),
): Promise<void> {
  await page.goto(`/login?returnTo=${returnTo}`);
  await page.getByRole("button", { name: "로그인" }).click();
  await page.locator("#login-name").fill(login);
  await page.locator("#login-password").fill(password);
  await page.locator("form", { has: page.locator("#login-password") }).getByRole("button").click();
  await page.waitForURL((url) => url.pathname === returnTo);
}

export async function accessible(page: Page): Promise<void> {
  const { violations } = await new AxeBuilder({ page }).analyze();
  expect(violations).toEqual([]);
}
