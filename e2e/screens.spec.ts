// What a page shows before any service answers it: run on the web's production build, whose services nobody stands in for.
import { expect, type Page } from "@playwright/test";
import { accessible, test } from "./people.ts";

const parcel = "parcel:9999900501107370000.summary";
const listing = "listing:0193b1e2-7c4a-7d3e-8f21-9a0b1c2d3e4f.summary";

const stack = (page: Page) => new URL(page.url()).searchParams.get("p");

test("로그인하지 않은 사람: 첫 화면은 매물, 회원 화면은 로그인으로", async ({ page }) => {
  await page.goto("/");
  await page.waitForURL((url) => url.pathname === "/listings");
  await expect(page.getByRole("heading").first()).toBeVisible();
  await accessible(page);
  // A member's page says what it is for and keeps its address, the one it had before too.
  await page.goto("/profile");
  await page.waitForURL((url) => url.pathname === "/me");
  await expect(page.getByText("로그인이 필요해요")).toBeVisible();
  await accessible(page);
  // One that failed waits to be asked: nothing answers behind this build.
  await page.goto("/login?error=idp");
  await expect(page.getByRole("heading", { name: "로그인", exact: true })).toBeVisible();
  await accessible(page);
  await page.goto("/forbidden");
  await expect(page.getByRole("heading", { name: "볼 수 없는 화면이에요" })).toBeVisible();
  await accessible(page);
});

test("패널: 주소 그대로 열리고, 뒤로 가기·새로 고침·닫기가 주소를 따른다", async ({ page, isMobile }) => {
  // Beside the page on a wide screen, over it on a phone.
  const panel = (name: string) => page.getByRole(isMobile ? "dialog" : "region", { name, exact: true });
  await page.goto("/listings?p=invalid:bad.thing");
  await expect(page.getByRole("heading").first()).toBeVisible();
  await expect(panel("필지")).toHaveCount(0);

  await page.goto(`/listings?p=${parcel}`);
  await expect(panel("필지").getByRole("button", { name: "다시 시도" })).toBeVisible();
  await accessible(page);

  await page.goto(`/listings?p=${parcel}>${listing}`);
  await expect(panel("매물")).toBeVisible();
  if (!isMobile) await expect(page.getByRole("navigation", { name: "경로" })).toContainText("필지");
  await page.goBack();
  await expect.poll(() => stack(page)).toBe(parcel);
  await page.reload();
  await expect(panel("필지")).toBeVisible();
  // The panel takes the focus once it runs, and hears the keyboard from then on.
  await expect.poll(() => panel("필지").evaluate((shown) => shown.contains(document.activeElement))).toBe(true);
  if (isMobile) await page.getByRole("button", { name: /이전/ }).click();
  else await page.keyboard.press("Escape");
  await expect(panel("필지")).toHaveCount(0);
  expect(stack(page)).toBeNull();
});
