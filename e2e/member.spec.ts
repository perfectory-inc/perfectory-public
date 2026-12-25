import { expect } from "@playwright/test";
import { accessible, setting, signIn, test } from "./people.ts";

test("회원: 로그인하면 보려던 화면이 열리고, 없는 주소는 없다고 말한다", async ({ page }) => {
  await signIn(page, "/profile");
  await expect(page.getByRole("heading", { name: "내 정보" })).toBeVisible();
  await accessible(page);
  // The member stands for a business already: the page names it and asks for no kind, another business alone is offered.
  await page.goto("/me/brokerage");
  await expect(page.getByRole("heading", { name: "내 소속" })).toBeVisible();
  await expect(page.getByText("어느 쪽이세요?")).toHaveCount(0);
  await page.getByRole("button", { name: "다른 사업자도 인증하기" }).click();
  await expect(page.getByRole("button", { name: "사진이 없으면 직접 적기" })).toBeVisible();
  await accessible(page);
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

test("회원: 로그아웃하면 그 전의 쿠키로는 아무것도 열리지 않고, 다시 로그인된다", async ({ page, request }) => {
  await signIn(page, "/profile");
  const home = new URL("/", page.url()).href;
  const cookie = (await page.context().cookies(home)).map(({ name, value }) => `${name}=${value}`).join("; ");
  const read = async () => (await request.get("/api/platform/v1/me/standing", { headers: { cookie } })).status();
  expect(await read()).toBe(200);
  const ending = page.waitForResponse((answer) => new URL(answer.url()).pathname === "/oidc/v1/end_session");
  await page.getByRole("main").getByRole("button", { name: "로그아웃", exact: true }).click();
  // The issuer ends its own session before it sends the browser back; one it cannot end goes to its own page.
  expect(await (await ending).headerValue("location")).toBe(home);
  await page.waitForURL((url) => url.pathname === "/listings");
  expect(await read()).toBe(401);
  await signIn(page, "/profile");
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

test("회원: 화면이 쓰는 새 중계로 읽고, 쓰고, 서류를 올린다", async ({ page }) => {
  await signIn(page, "/profile");
  const paper = [...(await page.screenshot())];
  const call = (method: string, path: string, file?: number[]) =>
    page.evaluate(
      async ({ method, path, file }) => {
        const body = file ? new Blob([new Uint8Array(file)], { type: "image/png" }) : null;
        const answer = await fetch(`/api/platform/v1${path}`, { method, body });
        const text = await answer.text();
        return { status: answer.status, json: text ? JSON.parse(text) : null };
      },
      { method, path, file },
    );
  expect(await call("GET", "/me/standing")).toMatchObject({ status: 200, json: { state: "member" } });
  const target = "99999000-0000-7000-8000-000000000001";
  expect((await call("PUT", `/me/interests/parcel/${target}`)).status).toBe(201);
  expect((await call("PUT", `/me/interests/parcel/${target}`)).status).toBe(200);
  expect((await call("GET", "/me/interests?target_kind=parcel")).json).toMatchObject([{ target_id: target }]);
  expect((await call("DELETE", `/me/interests/parcel/${target}`)).status).toBe(204);
  const kept = await call("POST", "/me/documents?kind=business_certificate", paper);
  expect(kept).toMatchObject({ status: 200, json: { kind: "business_certificate" } });
  expect((await call("GET", `/me/documents/${kept.json.document_id}`)).status).toBe(200);
  // What staff alone may ask is not relayed at all.
  expect((await call("GET", "/members")).status).toBe(404);
});
