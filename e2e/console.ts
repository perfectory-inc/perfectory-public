import type { Page } from "@playwright/test";
import { send, setting } from "./people.ts";

/** The staff console. */
export const consoleUrl = `https://${setting("CONSOLE_HOST")}`;

/** Answers the login server's own pages, which ask for the password and maybe for the name before it, and arrives at the
 * console. */
export async function enterConsole(page: Page, login: string, password: string): Promise<void> {
  const name = page.locator('input[name="loginName"]');
  const secret = page.locator('input[type="password"]');
  await name.or(secret).first().waitFor();
  if (await name.isVisible()) await send(page, name, login);
  await send(page, secret, password);
  await page.waitForURL((url) => url.origin === consoleUrl);
}
