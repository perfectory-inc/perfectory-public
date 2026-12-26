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
  const panel = (name: string) => page.getByRole("region", { name, exact: true });
  await page.goto("/listings?p=invalid:bad.thing");
  await expect(page.getByRole("heading").first()).toBeVisible();
  await expect(panel("필지")).toHaveCount(0);

  await page.goto(`/listings?p=${parcel}`);
  await expect(panel("필지").getByRole("button", { name: "다시 불러오기" })).toBeVisible();
  await accessible(page);

  await page.goto(`/listings?p=${parcel}>${listing}`);
  await expect(panel("매물")).toBeVisible();
  await expect(panel("매물").getByRole("button", { name: "뒤로" })).toBeVisible();
  await page.goBack();
  await expect.poll(() => stack(page)).toBe(parcel);
  await page.reload();
  // The server draws the panel before it listens: what it says once it has asked is the browser's own.
  await expect(panel("필지").getByRole("button", { name: "다시 불러오기" })).toBeVisible();
  // On a phone a parcel leaves half of the map, and closes as a sheet does.
  if (isMobile) await panel("필지").getByRole("button", { name: "닫기" }).click();
  else await page.keyboard.press("Escape");
  await expect(panel("필지")).toHaveCount(0);
  expect(stack(page)).toBeNull();
});

test("화면의 파일을 못 받으면 어느 화면의 무엇인지 서버에 알린다", async ({ page }) => {
  // Playwright does not show what a beacon carries in WebKit, so the page keeps it.
  const lines: string[] = [];
  await page.exposeFunction("kept", (line: string) => lines.push(line));
  await page.addInitScript(() => {
    const send = navigator.sendBeacon.bind(navigator);
    navigator.sendBeacon = (to, line) => {
      (window as unknown as { kept: (line: unknown) => void }).kept(line);
      return send(to, line);
    };
  });
  // Naver refuses the key of a test, which is another fault and may be told first: here its program never comes.
  await page.route("https://oapi.map.naver.com/**", () => {});
  await page.goto("/listings");
  await expect(page.getByRole("heading").first()).toBeVisible();
  // As after a deployment that took this tab's files away.
  await page.route("**/_next/static/chunks/**", (route) => route.abort());
  const told = page.waitForRequest("**/api/faults");
  await page.evaluate((opened) => history.pushState(null, "", `/listings?p=${opened}`), parcel);
  await told;
  await expect.poll(() => lines.length).toBeGreaterThan(0);
  const line = JSON.parse(lines[0] ?? "");
  expect(line).toMatchObject({ screen: "/listings", number: expect.stringMatching(/^\d{8}$/) });
  expect(["page_broken", "uncaught"]).toContain(line.kind);
  expect(line.at).toMatch(/^chunks\/.+\.js:\d+:\d+$/);
  expect(lines.join()).not.toContain(parcel);
});
