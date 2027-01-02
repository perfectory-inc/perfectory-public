import { truncateSync, writeFileSync } from "node:fs";
import { devices, expect, type Page } from "@playwright/test";
import { consoleUrl, enterConsole } from "./console.ts";
import { call, person, setting, signIn, test } from "./people.ts";

/** Told apart from every other listing by its words alone. */
const words = `흐름 시험 매물 ${Date.now()}`;

/** The address search, the parcel's record and its register are served outside this stack: a made-up parcel answers for them. */
async function standInParcel(page: Page): Promise<void> {
  const pnu = "9999900101100010000";
  const headers = { "access-control-allow-origin": "*" };
  await page.route("**/v1/search?*", (route) =>
    route.fulfill({
      headers,
      json: {
        query: "가상동 1",
        lots: [{ pnu, place_id: "p1", label: "가상도 가상시 가상동 1", matched: "exact" }],
        ended_lots: [],
        groups: [],
      },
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
  await expect(page.getByText("올리지 못했어요")).toContainText(says);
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

  /** The question the panel asks now, and the button that answers it. */
  const asked = (question: string) => expect(member.getByRole("heading", { name: question })).toBeVisible();
  const go = (name: string) => member.getByRole("button", { name, exact: true }).click();

  await test.step("회원이 로그인한다", async () => {
    await signIn(member, "/listings/new");
    await asked("매물 종류를 골라 주세요");
  });

  await test.step("회원이 물음에 하나씩 답해 사진과 함께 매물을 올린다", async () => {
    await standInParcel(member);
    await member.getByText("공장", { exact: true }).click();
    // A question without its answer stays, and says what is lacking.
    await go("다음");
    await expect(member.getByText("매매인지 임대인지 골라 주세요")).toBeVisible();
    await member.getByText("매매", { exact: true }).click();
    await go("다음");

    await asked("주소를 알려 주세요");
    await member.getByRole("textbox", { name: "주소 찾기" }).fill("가상동 1");
    await member.getByRole("button", { name: "가상도 가상시 가상동 1", exact: true }).click();
    await expect(member.getByText("330.5㎡")).toBeVisible();
    await go("다음");

    // What is offered has no answer chosen for it.
    await asked("무엇을 파나요?");
    await expect(member.getByRole("radio", { checked: true })).toHaveCount(0);
    await member.getByText("호실·일부", { exact: true }).click();
    await go("다음");
    await asked("어디를 파나요?");
    await member.getByRole("button", { name: /연면적 1,200㎡/ }).click();
    await member.getByRole("group", { name: /연면적 1,200㎡/ }).getByText("2층", { exact: true }).click();
    await go("다음");

    await asked("얼마에 파나요?");
    await member.getByRole("textbox", { name: /^매매가/ }).fill("1234567000");
    await expect(member.getByText("12억 3,456만 7,000원").first()).toBeVisible();
    await go("다음");

    await asked("사진을 올려 주세요");
    const most = Number(setting("PHOTO_MAX_BYTES"));
    const tooLarge = test.info().outputPath("too-large.jpg");
    // A picture still, whatever follows it: what is none is told on the screen and goes nowhere.
    writeFileSync(tooLarge, (await picture(member)).buffer);
    truncateSync(tooLarge, most + 1);
    await member.locator('input[type="file"]').setInputFiles({
      name: "page.jpg",
      mimeType: "image/jpeg",
      buffer: Buffer.from("<html>403 Forbidden</html>"),
    });
    await expect(member.getByText("page.jpg 파일은 사진으로 열리지 않아요")).toBeVisible();
    await refusedPhoto(member, tooLarge, 422, `${most / 1024 / 1024}MB까지`);
    // The photo shows before it is kept, and its answer would be read as the next one's.
    const kept = member.waitForResponse((response) => /\/listings\/photos\/[^/]+$/.test(response.url()));
    await member.locator('input[type="file"]').setInputFiles(await picture(member));
    expect((await kept).status()).toBe(200);
    await expect(member.getByRole("button", { name: /^대표 사진/ })).toBeVisible();
    // The seed left the member one upload for the day, and that was it.
    await refusedPhoto(member, await picture(member), 429, `${setting("PHOTOS_A_DAY")}장까지`);
    await expect(member.getByRole("button", { name: /^사진 2/ })).toHaveCount(0);
    await go("다음");

    await asked("매물을 소개해 주세요");
    await member.getByRole("textbox", { name: "설명" }).fill(words);
    await go("다음");
    await asked("누구에게 보여 줄까요?");
    // What was answered is there after the page is opened again.
    await member.reload();
    await asked("누구에게 보여 줄까요?");
    await go("다음");
    await asked("입주와 시설을 알려 주세요");
    await member.getByRole("textbox", { name: "층고" }).fill("8.5");
    await go("다음");

    await asked("이대로 올릴까요?");
    await expect(member.getByText("직거래", { exact: true })).toBeVisible();
    // Nothing here is refused for its business, so one refusal stands in: its words are what the screen says.
    const closed = "사무소나 사업자가 영업 중이 아니어서 매물을 올릴 수 없습니다.";
    await member.route(
      (url) => url.pathname === "/api/platform/v1/listings",
      (route) => route.fulfill({ status: 409, json: { code: "organization_not_open", detail: closed } }),
      { times: 1 },
    );
    await go("매물 등록");
    await expect(member.getByText(closed)).toBeVisible();
    await go("매물 등록");
    // A direct listing asks for its deed as soon as it is saved, and is saved even when that waits.
    await asked("등기부를 올려 주세요");
    await go("나중에");
    const mine = member.getByRole("button", { name: /12억 3,456만 7,000원, 아직 안 올렸어요$/ });
    await mine.click();
    await expect(member.getByRole("heading", { name: "매물 고치기" })).toBeVisible();
    await expect(member.getByText(words)).toBeVisible();
    await expect(member.getByText(/층고 8\.5m/)).toBeVisible();
    await shown(member.locator("main img, section img").last());
  });

  const visitor = await person(browser, refused);
  const id = new URL(member.url()).pathname.split("/").pop() ?? "";
  /** The listing's own page as someone who never signed in is served it: all that is written in it, and its names. */
  const ownPage = async (headers: Record<string, string> = {}) => {
    const answer = await visitor.request.get(`/listings/${id}`, { headers });
    const text = await answer.text();
    expect([answer.status(), answer.headers()["cache-control"]]).toEqual([200, expect.stringContaining("no-store")]);
    return {
      told: [words, "1234567000", "12억 3,456만", "가상시 가상동"].filter((one) => text.includes(one)),
      /** What is there to read before any code comes. */
      drawn: await visitor.evaluate((served) => {
        const page = new DOMParser().parseFromString(served, "text/html");
        for (const script of page.querySelectorAll("script")) script.remove();
        return page.documentElement.textContent;
      }, text),
      names: [/<title>([^<]*)/, /property="og:title" content="([^"]*)/].map((name) => name.exec(text)?.[1]),
      head: text.slice(0, text.indexOf("</head>")),
    };
  };
  const site = "공짱 — 산업용 부동산 정보";
  const unsaid = { told: [], names: [site, site] };
  const its = "공장 매매 12억 3,456만 7,000원, 가상시 가상동 — 공짱";

  await test.step("등기부를 붙여 검토를 요청한다", async () => {
    await go("검토 요청");
    await asked("등기부를 올려 주세요");
    await member.locator('input[type="file"]').first().setInputFiles(await picture(member));
    // The member service hears of a new listing at the relay's next look (5 s); until then the screen sends it again.
    await go("검토 요청");
    await expect(member.getByRole("heading", { name: "검토를 요청했어요" })).toBeVisible({ timeout: 30_000 });
  });

  const card = visitor.locator(".press-card").filter({ hasText: words });
  await test.step("승인 전에는 아무에게도 안 보인다", async () => {
    await visitor.goto("/listings");
    await visitor.waitForLoadState("networkidle");
    await expect(card).toHaveCount(0);
    expect(await ownPage()).toMatchObject(unsaid);
  });

  const staff = await person(browser, refused);
  await test.step("직원이 콘솔에서 승인한다", async () => {
    await staff.goto(consoleUrl);
    await staff.getByRole("link", { name: "로그인" }).or(staff.getByRole("button", { name: "로그인" })).click();
    await enterConsole(staff, setting("STAFF_LOGIN"), setting("PASSWORD"));
    await staff.goto(`${consoleUrl}/listings`);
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
    await staff.goto(`${consoleUrl}/flow/catalog`);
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
    await expect(card.getByText("건물 일부", { exact: true })).toBeVisible();
    // The land is read after the listing is written, its address with it.
    await expect.poll(async () => (await ownPage()).names, { timeout: 60_000 }).toEqual([its, its]);
    expect((await ownPage()).drawn).toContain(words);
    // What draws a link's card reads the head alone.
    expect((await ownPage({ "user-agent": "facebookexternalhit/1.1" })).head).toContain(its);
  });

  await test.step("아이폰 사파리에서 매물을 눌러 자세히 본다", async () => {
    const safari = await playwright.webkit.launch();
    const phone = await person(safari, refused, devices["iPhone 15"]);
    await phone.goto("/listings");
    await phone.getByRole("button", { name: "판 올리기" }).click();
    await phone.locator(".press-card").filter({ hasText: words }).click();
    const detail = phone.getByRole("region", { name: /매매$/ });
    await expect(detail.getByText(words)).toBeVisible();
    await shows(phone, detail);
    await safari.close();
  });

  const published = `https://${setting("API_HOST")}/v1/listings`;
  /** What the public answers give someone who never signed in: the list, the listing itself and the whole map's tile. */
  const told = async (id: string) => {
    const [list, one, tile] = await Promise.all(
      ["", `/${id}`, "/tiles/0/0/0"].map((path) => visitor.request.get(`${published}${path}`)),
    );
    if (!list || !one || !tile) throw new Error("three were asked");
    expect([list.status(), tile.status()]).toEqual([200, 200]);
    const texts = [await list.text(), await one.text(), (await tile.body()).toString("latin1")];
    return { seen: [texts[0]?.includes(id), one.ok(), texts[2]?.includes(id)], text: texts.join() };
  };
  const everywhere = { seen: [true, true, true] };
  const nowhere = { seen: [false, false, false] };
  const why = "주소가 실제와 달라요";

  const buyer = await person(browser, refused);
  let talk = "";
  const seller = member;
  const say = (who: Page, text: string) => call(who, "POST", `${talk}/messages`, { json: { text } });
  const meet = (who: Page, starts: number) =>
    call(who, "POST", `${talk}/visits`, { json: { starts_at: new Date(starts).toISOString(), place: "합성 정문" } });
  const read = async (who: Page) => (await call(who, "GET", talk)).json;
  const day = 24 * 60 * 60 * 1000;
  /** Writes `text` in the open conversation and sends it, as a person does. */
  const write = async (who: Page, text: string) => {
    await who.getByRole("textbox", { name: "보낼 글" }).fill(text);
    await who.getByRole("button", { name: "보내기", exact: true }).click();
  };

  await test.step("손님이 매물에 글을 보내고, 만날 약속을 서로 정한다", async () => {
    await signIn(buyer, "/me", setting("MEMBER_LOGIN").replace(/1$/, "3"));
    await buyer.goto(`/listings/${id}`);
    await buyer.getByRole("button", { name: "연락하기", exact: true }).click();
    await buyer.getByRole("dialog", { name: "어떻게 연락할까요?" }).getByRole("button", { name: /^직접 연락하기/ }).click();
    await write(buyer, "합성 물음");
    await buyer.waitForURL(/\/me\/contact\/[0-9a-f-]{36}$/);
    talk = `/me/conversations/${new URL(buyer.url()).pathname.split("/").pop()}`;
    await seller.goto(new URL(buyer.url()).pathname);
    await expect(seller.getByText("합성 물음", { exact: true }).first()).toBeVisible();
    // The land is read after the listing is written, its address with it.
    await expect.poll(async () => (await read(buyer)).listing.address, { timeout: 60_000 }).toBe("가상도 가상시 가상동 1");
    const proposed = await meet(buyer, Date.now() + 2 * day);
    expect(proposed.status, JSON.stringify(proposed.json)).toBe(200);
    expect((await call(seller, "POST", `${talk}/visits/2/agree`)).status).toBe(200);
    for (const who of [buyer, seller]) {
      expect((await read(who)).visit).toMatchObject({ number: 2, place: "합성 정문" });
      const told = (await call(who, "GET", "/me/notifications")).json;
      expect(told).toContainEqual(expect.objectContaining({ kind: "conversation_message" }));
    }
  });

  await test.step("쓴 사람이 지운 글은 상대에게 안 보이고, 신고하면 직원은 본다", async () => {
    const rude = "합성 욕설";
    expect((await say(seller, rude)).status).toBe(200);
    expect((await call(seller, "DELETE", `${talk}/messages/4`)).status).toBe(204);
    const { messages } = (await call(buyer, "GET", `${talk}/messages`)).json;
    expect(messages).toContainEqual(expect.objectContaining({ number: 4, text: "", unsent: true }));
    const report = { reason: "abuse", memo: "합성 덧붙임" };
    expect((await call(buyer, "POST", `${talk}/messages/4/report`, { json: report })).status).toBe(200);

    await staff.goto(`${consoleUrl}/talk-reports`);
    await staff.getByRole("link", { name: "욕설", exact: true }).click();
    await expect(staff.getByText(rude, { exact: true }).first()).toBeVisible();
    await expect(staff.getByText("합성 덧붙임")).toBeVisible();
    await expect(staff.getByText(/쓴 사람이 지움/)).toBeVisible();
    await staff.getByRole("button", { name: "조치함", exact: true }).click();
    await staff.getByRole("alertdialog").getByRole("button", { name: "조치함", exact: true }).click();
    await expect(staff.getByText("결정함", { exact: true })).toBeVisible();
  });

  await test.step("직원이 이유를 적어 내리면 손님의 목록과 상세와 지도에서 사라진다", async () => {
    // The land is read after the listing is written, its point with it.
    await expect.poll(() => told(id), { timeout: 60_000 }).toMatchObject(everywhere);
    await staff.goto(`${consoleUrl}/listings/${id}`);
    await staff.getByRole("button", { name: "매물 내리기", exact: true }).click();
    const takeDown = staff.getByRole("alertdialog");
    await takeDown.getByLabel("내리는 이유 (매도자에게 그대로 보여요)").fill(why);
    await takeDown.getByLabel("메모 (직원끼리만 봐요)").fill(`${why} (직원 메모)`);
    await takeDown.getByRole("button", { name: "매물 내리기", exact: true }).click();
    await expect(staff.getByText("매물을 내렸습니다.")).toBeVisible();
    await expect.poll(() => told(id)).toMatchObject(nowhere);
    expect((await told(id)).text).not.toContain(why);
    expect(await ownPage()).toMatchObject(unsaid);
    await visitor.goto("/listings");
    await visitor.waitForLoadState("networkidle");
    await expect(card).toHaveCount(0);
    // Who wrote about it still has the conversation, and no longer its address.
    expect((await read(buyer)).listing).toMatchObject({ category: "factory", address: null });
    expect((await read(seller)).listing.address).toBeTruthy();
  });

  await test.step("매도자는 그 이유를 그대로 읽고, 어느 매물인지 적힌 메일로 문의한다", async () => {
    await member.goto(`/me/listings/${id}`);
    await expect(member.getByText(why, { exact: true })).toBeVisible();
    await expect(member.getByText("직원 메모")).toHaveCount(0);
    const inquiry = await member.getByRole("link", { name: "이의가 있으면 문의하기" }).getAttribute("href");
    expect(decodeURIComponent(inquiry ?? "")).toMatch(new RegExp(`^mailto:${setting("INQUIRY_ADDRESS")}\\?subject=.*${id}`));
  });

  await test.step("직원이 되돌리면 세 곳에 다시 나온다", async () => {
    await staff.getByRole("button", { name: "내린 매물 되돌리기", exact: true }).click();
    const restore = staff.getByRole("alertdialog");
    await restore.getByLabel("되돌리는 이유 (직원끼리만 봐요)").fill("다시 보니 주소가 맞음");
    await restore.getByRole("button", { name: "되돌리기", exact: true }).click();
    await expect(staff.getByText("내리기 전 모습으로 되돌렸습니다.")).toBeVisible();
    await expect.poll(() => told(id)).toMatchObject(everywhere);
    expect((await told(id)).text).not.toContain(why);
    expect((await ownPage()).names).toEqual([its, its]);
    await visitor.goto("/listings");
    await expect(card).toHaveCount(1);
    await member.reload();
    await expect(member.getByText(words)).toBeVisible();
    await expect(member.getByText(why, { exact: true })).toHaveCount(0);
    expect((await read(buyer)).listing.address).toBeTruthy();
  });

  await test.step("손님이 차단하면 글도 약속도 가지 않고, 풀면 다시 간다", async () => {
    expect((await call(buyer, "POST", `${talk}/block`)).status).toBe(200);
    expect((await read(seller)).visit).toBeNull();
    for (const sent of [await say(seller, "합성 글"), await meet(seller, Date.now() + 2 * day)])
      expect(sent).toMatchObject({ status: 409, json: { code: "conversation_blocked" } });
    expect((await call(buyer, "POST", `${talk}/unblock`)).status).toBe(200);
    // Far enough that it is still to be told of a day before: run.sh sees both told.
    const again = await meet(seller, Date.now() + day + 20_000);
    expect(again.status, JSON.stringify(again.json)).toBe(200);
    expect((await call(buyer, "POST", `${talk}/visits/${again.json.number}/agree`)).status).toBe(200);
  });

  await test.step("손님이 사진을 골라 두고 보내지는 않는다", async () => {
    // Its files and its row are what their leaving has to find (run.sh).
    const kept = await call(buyer, "POST", `${talk}/photos`, { png: [...(await buyer.screenshot())] });
    expect(kept.status, JSON.stringify(kept.json)).toBe(200);
  });

  await test.step("두 사람이 대화를 열어 두면 서로의 글이 새로 고치지 않아도 나온다", async () => {
    for (const who of [buyer, seller]) {
      await who.goto(talk.replace("conversations", "contact"));
      await expect(who.getByText("합성 물음", { exact: true }).first()).toBeVisible();
    }
    for (const [from, to, text] of [[seller, buyer, "합성 대답"], [buyer, seller, "합성 되물음"]] as const) {
      await write(from, text);
      // Rung by the store, or asked for by the screen itself five seconds later.
      await expect(to.getByText(text, { exact: true }).first()).toBeVisible({ timeout: 10_000 });
    }
    // What is said comes with the news of it: neither screen reads the list or the messages again for each.
    let reads = 0;
    for (const who of [buyer, seller])
      who.on("request", (asked) => {
        if (asked.method() === "GET" && /\/me\/conversations(\/[^/]+\/messages)?(\?|$)/.test(asked.url())) reads += 1;
      });
    const took: number[] = [];
    for (let nth = 0; nth < 20; nth += 1) {
      const [from, to] = nth % 2 ? [buyer, seller] : [seller, buyer];
      const said = `합성 주고받기 ${nth}`;
      const start = Date.now();
      await write(from, said);
      await to.getByText(said, { exact: true }).first().waitFor({ timeout: 10_000 });
      took.push(Date.now() - start);
    }
    took.sort((a, b) => a - b);
    console.log(`글 20번: 가운데 ${took[10]}ms, 95% ${took[18]}ms, 가장 늦은 것 ${took[19]}ms, 다시 읽기 ${reads}번`);
    expect(reads).toBeLessThanOrEqual(20);
  });

  expect(refused, "what a page's security policy refused").toEqual([]);
});
