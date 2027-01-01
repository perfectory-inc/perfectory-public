import { writeFileSync } from "node:fs";
import { consoleUrl, enterConsole } from "./console.ts";
import { setting, signIn, test } from "./people.ts";

test("two members and a staff member stay signed in", async ({ browser }) => {
  const kept: Record<string, { name: string; value: string; domain: string; path: string }[]> = {};
  const logins = { seller: setting("MEMBER_LOGIN"), buyer: setting("MEMBER_LOGIN").replace(/1$/, "3") };
  for (const [who, login] of Object.entries(logins)) {
    const page = await (await browser.newContext()).newPage();
    await signIn(page, "/me", login);
    kept[who] = await page.context().cookies();
  }
  const staff = await (await browser.newContext()).newPage();
  await staff.goto(`${consoleUrl}/auth/login`);
  await enterConsole(staff, setting("STAFF_LOGIN"), setting("PASSWORD"));
  kept.staff = await staff.context().cookies();
  writeFileSync(setting("COOKIES"), JSON.stringify(kept));
});
