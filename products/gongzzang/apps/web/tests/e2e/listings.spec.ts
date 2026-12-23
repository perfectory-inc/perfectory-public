import { expect, test } from "@playwright/test";

test.describe("listings search", () => {
  test("/listings 는 로그인 없이 열리고, 회원 화면은 /login 으로", async ({ page }) => {
    await page.goto("/listings");
    expect(new URL(page.url()).pathname).toBe("/listings");
    await page.goto("/profile");
    await page.waitForURL(/\/login/, { timeout: 10000 });
    expect(page.url()).toContain("returnTo=%2Fprofile");
  });
});
