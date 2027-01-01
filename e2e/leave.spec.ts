import { expect, type Page } from "@playwright/test";
import { call, setting, signInForm, test } from "./people.ts";

// At the end of run.sh: the members of the other tests leave, by the ways their screens give them. Each is asked the new
// terms as they sign in, and may leave without agreeing.

/** Signs `login` in, which the new terms then stop. */
async function signInOwing(page: Page, login: string, password: string): Promise<void> {
  await (await signInForm(page, "/me", login, password)).click();
  await expect(page.getByRole("heading", { name: "약관이 바뀌었어요" })).toBeVisible();
}

/** Presses 「탈퇴하기」, and once more in the question it asks. Nothing of theirs opens after it. */
async function leave(page: Page): Promise<void> {
  await page.getByRole("button", { name: "탈퇴하기" }).click();
  const question = page.getByRole("dialog").or(page.getByRole("alertdialog"));
  await question.getByRole("button", { name: "탈퇴하기" }).click();
  await page.waitForURL((url) => url.pathname === "/listings");
  expect((await call(page, "GET", "/me/standing")).status).toBe(401);
}

test("새 약관에 동의한 회원은 내 정보에서 탈퇴한다", async ({ page }) => {
  await signInOwing(page, setting("MEMBER_LOGIN"), setting("PASSWORD"));
  await page.getByText("필수 약관에 모두 동의해요").click();
  await page.getByRole("button", { name: "동의하고 계속하기" }).click();
  await page.getByRole("link", { name: "탈퇴하기" }).click();
  await page.waitForURL((url) => url.pathname === "/me/leave");
  await leave(page);
});

test("새 약관에 동의하지 않는 회원은 묻는 화면에서 탈퇴한다", async ({ page }) => {
  await signInOwing(page, setting("MEMBER_LOGIN").replace(/1$/, "3"), setting("PASSWORD"));
  expect((await call(page, "PUT", "/me/saved-replies", { json: { texts: ["합성 답장"] } })).status).toBe(200);
  expect((await call(page, "PUT", "/me/interests/parcel/99999000-0000-7000-8000-000000000002")).status).toBe(201);
  await leave(page);
});

test("옛 회원도 묻는 화면에서 탈퇴한다", async ({ page }) => {
  await signInOwing(page, setting("OLD_LOGIN"), setting("OLD_PASSWORD"));
  await leave(page);
});

test("탈퇴한 회원이 다시 로그인하면 돌아올지 묻는다", async ({ page }) => {
  await signInOwing(page, setting("OLD_UNCONFIRMED"), setting("OLD_PASSWORD"));
  const seal = { png: [...(await page.screenshot())] };
  expect((await call(page, "POST", "/me/documents?kind=seal_certificate&statement=2026-12-24", seal)).status).toBe(200);
  await leave(page);
  await (await signInForm(page, "/me", setting("OLD_UNCONFIRMED"), setting("OLD_PASSWORD"))).click();
  await page.waitForURL((url) => url.pathname === "/come-back");
});
