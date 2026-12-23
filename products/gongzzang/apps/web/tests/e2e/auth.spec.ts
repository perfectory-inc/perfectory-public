import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

test.describe("auth flow", () => {
  test("/login is publicly accessible + a11y", async ({ page }) => {
    await page.goto("/login");
    await expect(page.getByRole("heading", { name: "로그인" })).toBeVisible();
    await expect(page.getByRole("button", { name: "로그인하기" })).toBeVisible();

    const accessibility = await new AxeBuilder({ page }).analyze();
    expect(accessibility.violations).toEqual([]);
  });

  test("unauthenticated /profile redirects to /login", async ({ page }) => {
    await page.goto("/profile");
    await page.waitForURL(/\/login/);
    expect(page.url()).toContain("returnTo=%2Fprofile");
  });

  test("/forbidden displays role-mismatch message + a11y", async ({ page }) => {
    await page.goto("/forbidden");
    await expect(page.getByRole("heading", { name: "접근 권한이 없어요" })).toBeVisible();

    const accessibility = await new AxeBuilder({ page }).analyze();
    expect(accessibility.violations).toEqual([]);
  });
});
