import { closeSync, ftruncateSync, openSync } from "node:fs";
import { type Browser, expect, type Page, test } from "@playwright/test";

function setting(name: string): string {
  const value = process.env[name];
  if (!value) throw new Error(`run.sh sets ${name}`);
  return value;
}
const web = `https://${setting("WEB_HOST")}`;
const consoleUrl = `https://${setting("CONSOLE_HOST")}`;
const password = setting("PASSWORD");
/** Told apart from every other listing by its words alone. */
const words = `흐름 시험 매물 ${Date.now()}`;

/** A person's own browser; what a page's security policy refuses is a failure, as members would see it. */
async function person(browser: Browser, refused: string[]): Promise<Page> {
  const page = await (await browser.newContext()).newPage();
  page.on("console", (message) => {
    // The map's own hosts are not stood in for; the policy lets them, the network does not.
    if (message.type() === "error" && /Content Security Policy/i.test(message.text())) refused.push(message.text());
  });
  return page;
}

async function picture(page: Page): Promise<{ name: string; mimeType: string; buffer: Buffer }> {
  return { name: "photo.jpg", mimeType: "image/jpeg", buffer: await page.screenshot({ type: "jpeg" }) };
}

/** Picks `file` as the listing's photo, which the listing service refuses with `status` and `why`. */
async function refusedPhoto(
  page: Page,
  file: Parameters<ReturnType<Page["locator"]>["setInputFiles"]>[0],
  status: number,
  why: string,
): Promise<void> {
  const answered = page.waitForResponse((response) => response.url().endsWith("/listings/photos"));
  await page.locator('input[type="file"]').setInputFiles(file);
  const answer = await answered;
  expect(answer.status()).toBe(status);
  expect((await answer.json()).detail).toBe(why);
  await expect(page.getByText("올리지 못했어요").last()).toBeVisible();
}

async function shows(page: Page, listing: ReturnType<Page["locator"]>): Promise<void> {
  await shown(listing.locator("img").first());
}

async function shown(picture: ReturnType<Page["locator"]>): Promise<void> {
  await picture.scrollIntoViewIfNeeded();
  await expect.poll(() => picture.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0);
}

test("로그인 → 매물 올림 → 승인 → 사진과 함께 보임", async ({ browser }) => {
  const refused: string[] = [];
  const member = await person(browser, refused);

  await test.step("회원이 로그인한다", async () => {
    await member.goto(`${web}/login?returnTo=/listings/new`);
    await member.getByRole("button", { name: "로그인" }).click();
    await member.locator("#login-name").fill(setting("MEMBER_LOGIN"));
    await member.locator("#login-password").fill(password);
    await member.locator("form", { has: member.locator("#login-password") }).getByRole("button").click();
    await expect(member.getByRole("heading", { name: "매물 등록" })).toBeVisible();
  });

  await test.step("회원이 사진과 함께 매물을 등록한다", async () => {
    await expect(member.locator("#lister")).toContainText("직거래");
    await member.locator("#pnu").fill("9999900101100010000");
    await member.locator("#category").selectOption({ index: 1 });
    await member.locator("#asset_type").selectOption({ index: 1 });
    await member.locator("#deal_type").selectOption("sale");
    await member.locator("#sale_price_krw").fill("1234567000");
    await member.locator("#visibility").selectOption("public");
    await member.locator("#description").fill(words);
    const most = Number(setting("PHOTO_MAX_BYTES"));
    const tooLarge = test.info().outputPath("too-large.jpg");
    const file = openSync(tooLarge, "w");
    ftruncateSync(file, most + 1);
    closeSync(file);
    await refusedPhoto(member, tooLarge, 422, `a photo is 1 to ${most} bytes`);
    await member.locator('input[type="file"]').setInputFiles(await picture(member));
    await expect(member.getByAltText("매물 사진 1")).toBeVisible();
    // The seed left the member one upload for the day, and that was it.
    const aDay = setting("PHOTOS_A_DAY");
    await refusedPhoto(member, await picture(member), 429, `a member uploads at most ${aDay} photos a day`);
    await expect(member.getByAltText("매물 사진 2")).toHaveCount(0);
    await member.getByRole("button", { name: "매물 등록" }).click();
    await expect(member.getByRole("heading", { name: "매물 고치기" })).toBeVisible();
    await shows(member, member.locator("fieldset"));
  });

  await test.step("등기부를 붙여 검토를 요청한다", async () => {
    await member.getByRole("button", { name: "검토 요청" }).click();
    const dialog = member.getByRole("dialog");
    const send = dialog.getByRole("button", { name: "검토 요청" });
    // The member service hears of a new listing at the relay's next look (5 s); until then its deed is asked for again.
    await expect(async () => {
      await dialog.locator('input[type="file"]').first().setInputFiles(await picture(member));
      await expect(send).toBeEnabled({ timeout: 3_000 });
    }).toPass({ timeout: 30_000 });
    await send.click();
    await expect(member.getByText("상태 검토 대기")).toBeVisible();
  });

  const visitor = await person(browser, refused);
  const card = visitor.getByTestId("listing-card").filter({ hasText: words });
  await test.step("승인 전에는 아무에게도 안 보인다", async () => {
    await visitor.goto(`${web}/listings`);
    await visitor.waitForLoadState("networkidle");
    await expect(card).toHaveCount(0);
  });

  await test.step("직원이 콘솔에서 승인한다", async () => {
    const staff = await person(browser, refused);
    await staff.goto(consoleUrl);
    await staff.getByRole("link", { name: "로그인" }).or(staff.getByRole("button", { name: "로그인" })).click();
    await staff.locator('input[name="loginName"]').fill(setting("STAFF_LOGIN"));
    await staff.locator('button[type="submit"]').click();
    await staff.locator('input[type="password"]').fill(password);
    await staff.locator('button[type="submit"]').click();
    await staff.waitForURL((url) => url.origin === consoleUrl);
    await staff.goto(`${consoleUrl}/#/listings`);
    await staff.locator("tbody a").first().click();
    await expect(staff.getByText(words)).toBeVisible();
    // The stand-in reader finds no words, so the deed waits for staff to paint it, and no decision is taken before.
    const paint = staff.getByRole("button", { name: "번호 가리기" });
    await expect(async () => {
      await staff.reload();
      await staff.getByRole("button", { name: "올린 서류 보기" }).click();
      await expect(paint).toBeVisible({ timeout: 3_000 });
    }).toPass({ timeout: 60_000 });
    await paint.click();
    const page = staff.getByAltText("등기부 1쪽");
    await shown(page);
    const at = await page.boundingBox();
    if (!at) throw new Error("the deed's page is on no screen");
    await staff.mouse.move(at.x + at.width * 0.2, at.y + at.height * 0.2);
    await staff.mouse.down();
    await staff.mouse.move(at.x + at.width * 0.5, at.y + at.height * 0.3, { steps: 5 });
    await staff.mouse.up();
    await staff.getByRole("button", { name: "1곳 가려서 저장" }).click();
    await expect(staff.getByText("직접 가려야 이 서류로")).toHaveCount(0);
    await shown(staff.getByAltText("등기부 1쪽"));
    await staff.getByRole("button", { name: "게시", exact: true }).click();
    await expect(staff.getByText("(으)로 기록했습니다")).toBeVisible();
  });

  await test.step("누구에게나 사진과 함께 보인다", async () => {
    await expect(async () => {
      await visitor.goto(`${web}/listings`);
      await expect(card).toHaveCount(1, { timeout: 5_000 });
    }).toPass({ timeout: 60_000 });
    await shows(visitor, card);
  });

  expect(refused, "what a page's security policy refused").toEqual([]);
});
