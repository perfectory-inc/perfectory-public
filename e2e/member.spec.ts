import { expect } from "@playwright/test";
import { accessible, setting, signIn, test } from "./people.ts";

test("회원: 로그인하면 보려던 화면이 열리고, 없는 주소는 없다고 말한다", async ({ page }) => {
  await signIn(page, "/profile");
  await expect(page.getByRole("heading", { name: "내 정보" })).toBeVisible();
  await accessible(page);
  // The member stands for a business already, and the page says what the service answered.
  await page.goto("/me/brokerage");
  await page.getByRole("radio", { name: "중개사무소예요" }).check();
  await page.getByLabel("중개사무소 등록번호").fill("99999-2026-00001");
  await page.getByLabel("대표자 이름").fill("합성 대표");
  await page.getByRole("button", { name: "신청하기", exact: true }).click();
  await expect(page.getByText("회사(사업자)에 소속된 회원은 중개사무소에 들 수 없어요")).toBeVisible();
  await page.goto("/nowhere");
  await expect(page.getByRole("heading", { name: "페이지를 찾을 수 없어요" })).toBeVisible();
  await accessible(page);
});

test("회원: 로그인 단추를 두 번 눌러도 한 번 로그인된다", async ({ page }) => {
  await page.goto("/login?returnTo=/profile");
  await page.getByRole("button", { name: "로그인" }).dblclick();
  await page.locator("#login-name").fill(setting("MEMBER_LOGIN"));
  await page.locator("#login-password").fill(setting("PASSWORD"));
  await page.locator("form", { has: page.locator("#login-password") }).getByRole("button").dblclick();
  await expect(page.getByRole("heading", { name: "내 정보" })).toBeVisible();
});

for (const [who, login] of [
  ["메일을 확인한", "OLD_LOGIN"],
  ["메일을 확인하지 않은", "OLD_UNCONFIRMED"],
] as const) {
  test(`${who} 옛 회원: 옛 비밀번호로 바로 로그인되고, 회원이라 약관만 다시 묻는다`, async ({ page }) => {
    await signIn(page, "/consents", setting(login), setting("OLD_PASSWORD"));
    await expect(page.getByRole("heading", { name: /^(바뀐 약관에 동의해 주세요|동의 관리)$/ })).toBeVisible();
  });
}
