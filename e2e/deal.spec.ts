import { expect } from "@playwright/test";
import { consoleUrl, enterConsole } from "./console.ts";
import { call, person, setting, signIn, test } from "./people.ts";

// After the listing's walk (playwright.config.ts), which leaves the one listing sent here out for sale. seed.sql says which
// brokerage takes requests, its fee and its terms.
test("공장 찾기 의뢰 → 담당자가 맡아 매물을 보냄 → 중개를 맡김 → 매도자에게 연락함 → 그만 찾음", async ({ browser }) => {
  const refused: string[] = [];
  const [buyer, staff, seller] = [await person(browser, refused), await person(browser, refused), await person(browser, refused)];
  // The one member here whose person was verified with a phone: the old service's (old-member.sql).
  const name = "홍길동";
  const next = (words: string) => buyer.getByRole("button", { name: words, exact: true }).click();
  const asked = (question: string) => expect(buyer.getByRole("heading", { name: question })).toBeVisible();
  let request = "";

  await test.step("회원이 물음에 답하고, 동의한 뒤에만 의뢰한다", async () => {
    // The regions are served outside this stack.
    await buyer.route(/\/v1\/regions([?:]|$)/, (route) => {
      const wide = { code: "99", legal_dong_code: "9900000000", level: "sido", name: "가상도", full_name: "가상도" };
      const city = { code: "99999", legal_dong_code: "9999900000", level: "sigungu", name: "가상시", full_name: "가상도 가상시" };
      const url = route.request().url();
      const json = url.includes(":lookup")
        ? { found: [{ asked: city.legal_dong_code, region: city }] }
        : { regions: [url.includes("parent=") ? city : wide] };
      return route.fulfill({ headers: { "access-control-allow-origin": "*" }, json });
    });
    await signIn(buyer, "/me/help", setting("OLD_LOGIN"), setting("OLD_PASSWORD"));
    await asked("어디에 쓸 곳을 찾으세요?");
    await buyer.getByText("직접 쓸 공장이나 창고", { exact: true }).click();
    await next("다음");
    await asked("어느 지역에서 찾으세요?");
    await buyer.getByRole("textbox", { name: "시·군·구 찾기" }).fill("가상시");
    await buyer.getByRole("button", { name: "가상시", exact: true }).click();
    await next("다음");
    await asked("무엇을 얼마쯤에 찾으세요?");
    await next("다음");
    await asked("꼭 있어야 하는 것이 있나요?");
    await buyer.getByRole("textbox", { name: "담당자에게 할 말" }).fill("합성 부탁");
    await next("다음");
    await asked("이대로 의뢰할까요?");
    await expect(buyer.getByText(/매매가의 0\.5%/).first()).toBeVisible();
    await next("의뢰하기");
    expect((await call(buyer, "GET", "/me/deal-requests")).json.items).toEqual([]);
    // The drawn box lies over the input, so the words are what a member presses.
    await buyer.getByText("[필수] 합성 제3자 제공", { exact: true }).click();
    const kept = buyer.waitForResponse((answer) => answer.request().method() === "POST" && answer.url().endsWith("/me/deal-requests"));
    await next("의뢰하기");
    const made = await kept;
    expect(made.status(), await made.text()).toBe(201);
    request = (await made.json()).request.request_id;
    await expect(buyer.getByText("의뢰가 접수됐어요. 담당자도 찾고 있어요")).toBeVisible();
  });

  await test.step("담당자가 의뢰를 맡고, 눌러야 이름과 번호를 보고, 매물을 골라 보낸다", async () => {
    await staff.goto(`${consoleUrl}/auth/login`);
    await enterConsole(staff, setting("STAFF_LOGIN"), setting("PASSWORD"));
    await staff.goto(`${consoleUrl}/deals`);
    await staff.getByRole("link", { name: /^매수 \d+$/ }).click();
    await expect(staff.getByRole("definition").getByText("합성 부탁")).toBeVisible();
    await staff.getByRole("button", { name: "내가 맡기", exact: true }).click();
    await staff.getByRole("alertdialog").getByRole("button", { name: "내가 맡기", exact: true }).click();
    await expect(staff.getByText("찾는 중", { exact: true })).toBeVisible();
    await expect(staff.getByText(name)).toHaveCount(0);
    await staff.getByRole("button", { name: "연락처 보기", exact: true }).click();
    await expect(staff.getByText(name, { exact: true })).toBeVisible();
    await expect(staff.getByText("010-0000-0000")).toBeVisible();
    await staff.getByRole("button", { name: "매물 골라 보내기" }).click();
    await staff.getByRole("row").getByRole("button", { name: "보내기", exact: true }).click();
    await staff.getByRole("alertdialog").getByRole("button", { name: "보내기", exact: true }).click();
    await expect(staff.getByText("매물을 보냈습니다")).toBeVisible();
  });

  await test.step("회원이 받은 직거래 매물의 중개를 맡긴다", async () => {
    await buyer.goto(`/me/contact/deal/${request}`);
    await expect(buyer.getByText("받은 매물 1개")).toBeVisible();
    await expect(buyer.getByRole("heading", { name: "찾고 있어요", exact: true })).toBeVisible();
    await buyer.getByRole("button", { name: "연락하기", exact: true }).click();
    await buyer.getByRole("dialog", { name: "어떻게 연락할까요?" }).getByRole("button", { name: /^중개 맡기기/ }).click();
    await expect(buyer.getByText(/^중개를 맡겼어요/).first()).toBeVisible();
    const kinds = (await call(buyer, "GET", "/me/notifications")).json.map(({ kind }: { kind: string }) => kind);
    expect(kinds).toEqual(expect.arrayContaining(["deal_request_received", "deal_listing_sent"]));
  });

  await test.step("담당자가 번호를 안 준 매도자에게 글을 보내고, 매수자는 그 대화를 못 연다", async () => {
    const words = `합성 연락 ${Date.now()}`;
    await staff.goto(`${consoleUrl}/deals/${request}`);
    await staff.getByRole("button", { name: "매도자 연락처 보기" }).click();
    await expect(staff.getByText("매도자가 번호를 알려 주는 데 동의하지 않았습니다")).toBeVisible();
    await staff.getByRole("button", { name: "매도자에게 채팅하기" }).click();
    const write = staff.getByRole("alertdialog");
    await write.getByLabel("보낼 글").fill(words);
    await write.getByRole("button", { name: "보내기", exact: true }).click();
    await staff.waitForURL(/\/talks\/[0-9a-f-]{36}$/);
    const talk = new URL(staff.url()).pathname.split("/").pop();
    await signIn(seller, "/me");
    await seller.goto(`/me/contact/${talk}`);
    await expect(seller.getByRole("log").getByText(words)).toBeVisible();
    expect((await call(seller, "GET", `/me/conversations/${talk}`)).json.for_a_buyer).toBe(true);
    expect((await call(buyer, "GET", `/me/conversations/${talk}`)).status).toBe(404);
  });

  await test.step("회원과 담당자가 서로 글을 주고받는다", async () => {
    await staff.goto(`${consoleUrl}/deals/${request}`);
    await buyer.getByRole("button", { name: "담당자와 채팅하기" }).click();
    await buyer.waitForURL(/\/me\/contact\/[0-9a-f-]{36}$/);
    for (const [from, to, words] of [[buyer, staff, "합성 물음"], [staff, buyer, "합성 대답"]] as const) {
      await from.getByRole("textbox", { name: "보낼 글" }).fill(words);
      await from.getByRole("button", { name: "보내기", exact: true }).click();
      await expect(to.getByText(words, { exact: true }).first()).toBeVisible();
    }
  });

  await test.step("그만 찾으면 담당자는 더 연락할 수 없다", async () => {
    await buyer.goto(`/me/contact/deal/${request}`);
    await buyer.getByRole("button", { name: "그만 찾기" }).click();
    await buyer.getByRole("dialog", { name: "그만 찾을까요?" }).getByRole("button", { name: "그만 찾기", exact: true }).click();
    await expect(buyer.getByRole("heading", { name: "끝났어요", exact: true })).toBeVisible();
    await staff.reload();
    await expect(staff.getByText("끝남", { exact: true })).toBeVisible();
    await expect(staff.getByRole("button", { name: /연락처 보기|매물 골라 보내기/ })).toHaveCount(0);
    await staff.goto(`${consoleUrl}/deals`);
    await expect(staff.getByText("기다리는 의뢰가 없습니다")).toBeVisible();
  });

  expect(refused, "what a page's security policy refused").toEqual([]);
});
