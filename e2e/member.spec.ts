import { expect } from "@playwright/test";
import { accessible, signIn, test } from "./people.ts";

test("회원: 로그인하면 보려던 화면이 열리고, 없는 주소는 없다고 말한다", async ({ page }) => {
  await signIn(page, "/profile");
  await expect(page.getByRole("heading", { name: "내 정보" })).toBeVisible();
  await accessible(page);
  await page.goto("/nowhere");
  await expect(page.getByRole("heading", { name: "페이지를 찾을 수 없어요" })).toBeVisible();
  await accessible(page);
});
