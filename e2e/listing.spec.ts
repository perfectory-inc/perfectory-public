import { closeSync, ftruncateSync, openSync } from "node:fs";
import { type Browser, type BrowserContextOptions, devices, expect, type Page } from "@playwright/test";
import { setting, signIn, test, watchPolicy } from "./people.ts";

const consoleUrl = `https://${setting("CONSOLE_HOST")}`;
/** Told apart from every other listing by its words alone. */
const words = `흐름 시험 매물 ${Date.now()}`;

/** A person's own browser. */
async function person(browser: Browser, refused: string[], options: BrowserContextOptions = {}): Promise<Page> {
  const page = await (await browser.newContext(options)).newPage();
  watchPolicy(page, refused);
  return page;
}

/** The address search, the parcel's record and its register are served outside this stack: a made-up parcel answers for them. */
async function standInParcel(page: Page): Promise<void> {
  const pnu = "9999900101100010000";
  const headers = { "access-control-allow-origin": "*" };
  await page.route("**/v1/search?*", (route) =>
    route.fulfill({
      headers,
      json: { lots: [{ pnu, place_id: "p1", label: "가상도 가상시 가상동 1", matched: "exact" }], groups: [] },
    }),
  );
  await page.route(`**/v1/parcels/by-pnu/${pnu}`, (route) =>
    route.fulfill({
      headers,
      json: {
        schema_version: "1",
        pnu,
        characteristics: { area_m2: 330.5, land_category: "공장용지" },
      },
    }),
  );
  await page.route("**/v1/regions:lookup?*", (route) =>
    route.fulfill({ headers, json: { found: [{ asked: "9999900101", region: { full_name: "가상도 가상시 가상동" } }] } }),
  );
  await page.route("**/v1/places:lookup?*", (route) => route.fulfill({ headers, json: { place_id: "p_1" } }));
  await page.route("**/v1/places/p_1/building-sites", (route) =>
    route.fulfill({ headers, json: { pnu, place_id: "p_1", area_m2: 330.5, sites: [] } }),
  );
  const building = (n: number, floor_area_m2: number) => ({
    id: `00000000-0000-8000-8000-00000000000${n}`,
    parcel_id: "00000000-0000-8000-8000-000000000009",
    register_pk: `99999-${n}`,
    purpose_code: "17000",
    purpose_name: "공장",
    structure_code: null,
    floor_area_m2,
    stories: 2,
    below_ground_floors: 0,
    has_rooftop: false,
    rooftop_usage: [],
    built_year: 2001,
    // The second floor has two uses: a line for each.
    floors: [1, 2, 2].map((floor, at) => ({
      floor_row_id: `${n}-${at}`,
      floor_kind: "above_ground",
      floor_number: floor,
      floor_index: floor,
    })),
    units: [],
  });
  await page.route(`**/v1/buildings/by-pnu/${pnu}?*`, (route) =>
    route.fulfill({
      headers,
      json: {
        schema_version: "foundation-platform.building_by_pnu_profile.v4",
        pnu,
        source: { table: "gold.building_panel", iceberg_snapshot_id: "1" },
        buildings: [building(1, 1200), building(2, 350), building(3, 20)],
        unlinked_units: [],
      },
    }),
  );
}

async function picture(page: Page): Promise<{ name: string; mimeType: string; buffer: Buffer }> {
  return { name: "photo.jpg", mimeType: "image/jpeg", buffer: await page.screenshot({ type: "jpeg" }) };
}

/** Picks `file` as the listing's photo, which the listing service refuses with `status`; the screen says its words. */
async function refusedPhoto(
  page: Page,
  file: Parameters<ReturnType<Page["locator"]>["setInputFiles"]>[0],
  status: number,
  says: string,
): Promise<void> {
  const answered = page.waitForResponse((response) => response.url().endsWith("/listings/photos"));
  await page.locator('input[type="file"]').setInputFiles(file);
  const answer = await answered;
  expect(answer.status()).toBe(status);
  await expect(page.getByText("올리지 못했어요").last()).toBeVisible();
  await expect(page.getByText(says).last()).toBeVisible();
}

async function shows(page: Page, listing: ReturnType<Page["locator"]>): Promise<void> {
  await shown(listing.locator("img").first());
}

async function shown(picture: ReturnType<Page["locator"]>): Promise<void> {
  await picture.scrollIntoViewIfNeeded();
  await expect.poll(() => picture.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0);
}

test("로그인 → 매물 올림 → 승인 → 사진과 함께 보임", async ({ browser, playwright }) => {
  const refused: string[] = [];
  const member = await person(browser, refused);

  await test.step("회원이 로그인한다", async () => {
    await signIn(member, "/listings/new");
    await expect(member.getByRole("heading", { name: "매물 등록" })).toBeVisible();
  });

  await test.step("회원이 사진과 함께 매물을 등록한다", async () => {
    await expect(member.locator("#lister")).toContainText("직거래");
    await standInParcel(member);
    await member.getByText("공장", { exact: true }).click();
    // How much is asked once it is known of what: till then neither the price nor whether it can be talked over.
    await expect(member.getByText("가격을 협의할 수 있어요")).toHaveCount(0);
    await member.getByText("매매", { exact: true }).click();
    await expect(member.getByText("가격을 협의할 수 있어요")).toBeVisible();
    await member.getByLabel("매물 주소").fill("가상동 1");
    await member.getByRole("button", { name: "가상도 가상시 가상동 1", exact: true }).click();
    await expect(member.getByText("330.5㎡ (100.0평) · 공장용지")).toBeVisible();
    // What is offered has no answer chosen for it, and the listing does not go up without one.
    const offered = member.getByRole("group", { name: "무엇을 파나요?" });
    await expect(offered.getByRole("radio", { checked: true })).toHaveCount(0);
    await member.locator("#sale_price_krw").fill("1");
    await member.getByRole("button", { name: "매물 등록" }).click();
    await expect(offered.getByText("골라 주세요")).toBeVisible();
    await expect(offered.getByRole("radio", { name: "땅과 건물 전부" })).toBeFocused();
    await offered.getByText("호실·일부", { exact: true }).click();
    await member.getByRole("button", { name: "공장의 층 고르기" }).first().click();
    await member.getByRole("checkbox", { name: "2층", exact: true }).check();
    await member.getByText("시설 정보 (선택)").click();
    await member.getByLabel("층고 (m)").first().fill("8.5");
    await member.locator("#sale_price_krw").fill("1234567000");
    await expect(member.getByText("12억 3,456만 7,000원")).toBeVisible();
    await member.locator("#description").fill(words);
    const most = Number(setting("PHOTO_MAX_BYTES"));
    const tooLarge = test.info().outputPath("too-large.jpg");
    const file = openSync(tooLarge, "w");
    ftruncateSync(file, most + 1);
    closeSync(file);
    await refusedPhoto(member, tooLarge, 422, `${most / 1024 / 1024}MB까지`);
    await member.locator('input[type="file"]').setInputFiles(await picture(member));
    await expect(member.getByAltText("매물 사진 1")).toBeVisible();
    // The seed left the member one upload for the day, and that was it.
    await refusedPhoto(member, await picture(member), 429, `${setting("PHOTOS_A_DAY")}장까지`);
    await expect(member.getByAltText("매물 사진 2")).toHaveCount(0);
    // Nothing here is refused for its business, so one refusal stands in: its words are what the screen says.
    const closed = "사무소나 사업자가 영업 중이 아니어서 매물을 올릴 수 없습니다.";
    await member.route(
      (url) => url.pathname === "/api/platform/v1/listings",
      (route) => route.fulfill({ status: 409, json: { code: "organization_not_open", detail: closed } }),
      { times: 1 },
    );
    await member.getByRole("button", { name: "매물 등록" }).click();
    await expect(member.getByText(closed)).toBeVisible();
    await member.getByRole("button", { name: "매물 등록" }).click();
    // A direct listing asks for its deed as soon as it is saved, and is saved even when that waits.
    await member.getByRole("dialog").getByRole("button", { name: "나중에" }).first().click();
    await expect(member.getByRole("heading", { name: "매물 고치기" })).toBeVisible();
    await expect(member.getByText("아직 안 올렸어요", { exact: true })).toBeVisible();
    await expect(offered.getByRole("radio", { name: "호실·일부" })).toBeChecked();
    await expect(member.getByRole("checkbox", { name: /연면적 1,200㎡/ })).toBeChecked({ indeterminate: true });
    await expect(member.getByRole("checkbox", { name: /연면적 20㎡/ })).not.toBeChecked();
    await expect(member.getByRole("checkbox", { name: "2층", exact: true })).toBeChecked();
    await member.getByText("시설 정보 (선택)").click();
    await expect(member.getByLabel("층고 (m)")).toHaveValue("8.5");
    await shows(member, member.getByRole("group", { name: "사진" }));
  });

  await test.step("등기부를 붙여 검토를 요청한다", async () => {
    await member.getByRole("button", { name: "검토 요청" }).click();
    const dialog = member.getByRole("dialog");
    const send = dialog.getByRole("button", { name: "검토 요청" });
    // The member service hears of a new listing at the relay's next look (5 s); until then the screen sends it again.
    await dialog.locator('input[type="file"]').first().setInputFiles(await picture(member));
    await expect(send).toBeEnabled({ timeout: 30_000 });
    await send.click();
    await expect(member.getByText("검토하고 있어요", { exact: true })).toBeVisible();
  });

  const visitor = await person(browser, refused);
  const card = visitor.getByTestId("listing-card").filter({ hasText: words });
  await test.step("승인 전에는 아무에게도 안 보인다", async () => {
    await visitor.goto("/listings");
    await visitor.waitForLoadState("networkidle");
    await expect(card).toHaveCount(0);
  });

  const staff = await person(browser, refused);
  await test.step("직원이 콘솔에서 승인한다", async () => {
    await staff.goto(consoleUrl);
    await staff.getByRole("link", { name: "로그인" }).or(staff.getByRole("button", { name: "로그인" })).click();
    // Zitadel's own page: a name written before its script runs is not heard, and its button stays shut.
    await expect(async () => {
      await staff.locator('input[name="loginName"]').fill("");
      await staff.locator('input[name="loginName"]').fill(setting("STAFF_LOGIN"));
      await expect(staff.locator('button[type="submit"]')).toBeEnabled({ timeout: 1_000 });
    }).toPass({ timeout: 20_000 });
    await staff.locator('button[type="submit"]').click();
    await staff.locator('input[type="password"]').fill(setting("PASSWORD"));
    await staff.locator('button[type="submit"]').click();
    await staff.waitForURL((url) => url.origin === consoleUrl);
    await staff.goto(`${consoleUrl}/#/listings`);
    await staff.locator("tbody a").first().click();
    await expect(staff.getByText(words)).toBeVisible();
    await expect(staff.getByText("호실·일부: 건물 일부 2층")).toBeVisible();
    // The stand-in reader finds no words, so the deed waits for staff to paint it, and no decision is taken before.
    const paint = staff.getByRole("button", { name: "번호 가리기" });
    await expect(async () => {
      await staff.reload();
      await staff.getByRole("button", { name: "등기부 보기" }).click();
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
    await staff.getByRole("alertdialog").getByRole("button", { name: "저장" }).click();
    await expect(staff.getByText("직접 가려야 이 서류로")).toHaveCount(0);
    await shown(staff.getByAltText("등기부 1쪽"));
    await staff.getByRole("button", { name: "공개", exact: true }).click();
    // Nobody read the deed, so the reviewer says who owns it, how they agreed and by what they know.
    const publish = staff.getByRole("alertdialog");
    await publish.getByRole("button", { name: /소유자 1/ }).click();
    await staff.getByRole("option", { name: /매물을 낸 본인/ }).click();
    await publish.getByLabel("읽은 소유자와 다르게 고른 이유").fill("그림으로 확인");
    await publish.getByRole("button", { name: "공개" }).click();
    await expect(staff.getByText("공개했습니다.")).toBeVisible();
  });

  await test.step("직원이 자료 하나를 열어 칸 목록을 본다", async () => {
    await staff.goto(`${consoleUrl}/#/flow/catalog`);
    const words = staff.getByRole("searchbox", { name: "이름이나 설명" });
    await words.fill("필지 경계");
    await words.press("Enter");
    await staff.getByRole("link", { name: "필지 경계", exact: true }).click();
    const columns = staff.getByRole("region", { name: "표의 칸" });
    await expect(columns.getByRole("rowheader", { name: "pnu", exact: true })).toBeVisible();
  });

  await test.step("누구에게나 사진과 함께 보인다", async () => {
    await expect(async () => {
      await visitor.goto("/listings");
      await expect(card).toHaveCount(1, { timeout: 5_000 });
    }).toPass({ timeout: 60_000 });
    await shows(visitor, card);
    await expect(card.getByText("건물 일부 · 2층")).toBeVisible();
  });

  await test.step("아이폰 사파리에서 매물을 눌러 자세히 본다", async () => {
    const safari = await playwright.webkit.launch();
    const phone = await person(safari, refused, devices["iPhone 15"]);
    await phone.goto("/listings");
    await phone.getByRole("button", { name: /^목록/ }).click();
    await phone.getByTestId("listing-card").filter({ hasText: words }).click();
    const detail = phone.getByRole("dialog");
    await expect(detail.getByText(words)).toBeVisible();
    await shows(phone, detail);
    await safari.close();
  });

  expect(refused, "what a page's security policy refused").toEqual([]);
});
