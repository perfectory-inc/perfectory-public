import { expect, test } from "@playwright/test";

test.describe("home entry", () => {
  test("sends a visitor to the listings, which open without signing in", async ({ page }) => {
    await page.goto("/");

    await page.waitForURL(/\/listings/, { timeout: 10000 });
    expect(page.url()).not.toContain("/login");
  });
});
