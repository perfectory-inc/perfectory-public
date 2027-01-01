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
  await page.goto("/company");
  await expect(page.getByRole("heading", { name: "회사 정보" })).toBeVisible();
  await accessible(page);
  await page.getByRole("link", { name: "자료 출처" }).click();
  await expect(page.getByRole("heading", { name: "대법원" })).toBeVisible();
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
  if (isMobile) {
    // The map keeps what was opened above the sheet, and learns its height from the board.
    const box = (part: string) => page.locator(part).last().evaluate((one) => one.getBoundingClientRect().toJSON());
    const off = async () => {
      const [board, sheet, low] = await Promise.all([".board", ".bottom-sheet__head", ".board__low"].map(box));
      return Math.abs(board.bottom - sheet.top - low.height);
    };
    await expect.poll(off).toBeLessThan(2);
    await panel("필지").getByRole("button", { name: "닫기" }).click();
  } else await page.keyboard.press("Escape");
  await expect(panel("필지")).toHaveCount(0);
  expect(stack(page)).toBeNull();
});

test("첫 매물은 지도의 프로그램을 기다리지 않고 묻는다", async ({ page }) => {
  // It neither comes nor fails, as on a slow phone. The map's own patience runs out at 20 seconds.
  await page.route((url) => url.hostname.endsWith("map.naver.com"), () => {});
  const asked = page.waitForRequest((request) => new URL(request.url()).pathname === "/v1/listings", { timeout: 10_000 });
  await page.goto("/listings", { waitUntil: "commit" });
  await asked;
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
  // Naver refuses the key of a test, which is another fault: here its program never comes, and the page's load, which
  // waits for it, may not either. Once it is asked for, the page listens.
  await page.route("https://oapi.map.naver.com/**", () => {});
  const listens = page.waitForRequest("https://oapi.map.naver.com/**");
  await page.goto("/listings", { waitUntil: "commit" });
  await listens;
  // As after a deployment that took this tab's files away.
  await page.route("**/_next/static/chunks/**", (route) => route.abort());
  const told = page.waitForRequest("**/api/faults");
  await page.evaluate((opened) => history.pushState(null, "", `/listings?p=${opened}`), parcel);
  await told;
  // What stands on the map may have been on its way still: losing that is another fault, and may be told first.
  const other = () => lines.map((line) => JSON.parse(line)).find(({ kind }) => kind !== "map_failed");
  await expect.poll(other).toBeTruthy();
  const line = other();
  expect(line).toMatchObject({ screen: "/listings", number: expect.stringMatching(/^\d{8}$/) });
  expect(["page_broken", "uncaught"]).toContain(line.kind);
  expect(line.at).toMatch(/^chunks\/.+\.js:\d+:\d+$/);
  expect(lines.join()).not.toContain(parcel);
});

/** The map program, as far as our layers ask: whatever else is called answers with itself. */
const MAP_PROGRAM = `
  const any = new Proxy(function () {}, {
    get: (_, name) => (name === Symbol.toPrimitive ? () => 0 : name === "then" ? undefined : any),
    apply: () => any,
    construct: () => any,
  });
  const over = (own) => new Proxy(own, { get: (_, name) => (name in own ? own : any)[name] });
  const bounds = { getWest: () => 127.123, getEast: () => 127.123, getSouth: () => 36.123, getNorth: () => 36.123 };
  const mapbox = over({
    addSource: () => {}, getStyle: () => ({}), queryRenderedFeatures: () => [], getZoom: () => 15, getBounds: () => bounds,
    getSource: () => undefined, getLayer: () => ({}), isMoving: () => false,
  });
  const map = over({ _mapbox: mapbox, getElement: () => document.createElement("div"), getZoom: () => 15 });
  window.naver = { maps: over({ Map: function () { return map; } }) };
  window.__naverMapsLoaded();
`;

test("지도에 겹쳐 보기: 늦게 온 답이 이미 보이는 단추를 움직이지 않는다", async ({ page }) => {
  const kindOf = (address: string) => new URL(address).searchParams.get("kind");
  let answer = () => {};
  const late = new Promise<void>((resolve) => {
    answer = resolve;
  });
  await page.route("https://oapi.map.naver.com/**", (route) =>
    route.fulfill({ contentType: "text/javascript", body: MAP_PROGRAM }),
  );
  await page.route("**/v1/deals/**", async (route) => {
    await late;
    const none = { basis: "land", deal_count: 0 };
    const region = {
      code: "99999005",
      name: "가상동",
      lat: 36.123,
      lon: 127.123,
      deal_count: 9,
      placed_deal_count: 0,
      whole_price: none,
      whole_price_by_building: { ...none, basis: "building" },
      unit_price: { ...none, basis: "building" },
    };
    const json = route.request().url().includes("/regions")
      ? { kind: kindOf(route.request().url()), level: "legal_dong", from: "2098-03-01", to: "2099-02-28", regions: [region] }
      : {
          parcels: { pnu: [], lat: [], lon: [], deal_count: [] },
          deals: { kind: [], sold: [], deal_date: [], amount_10k_krw: [], price_10k_krw_per_m2: [], price_basis: [], estimated: [] },
          left_out_deal_count: 0,
        };
    await route.fulfill({ json, headers: { "access-control-allow-origin": "*" } });
  });
  await page.goto("/listings?deals&map=36.123,127.123,15");
  await page.getByRole("button", { name: /레이어 고르기/ }).click();
  const layers = page.getByRole("dialog", { name: "지도에 겹쳐 보기" });
  const tops = () =>
    layers
      .locator("button, label")
      .evaluateAll((all) => all.map((one) => [one.textContent, Math.round(one.getBoundingClientRect().top)]));
  // A press on a sheet still on its way makes Playwright scroll to it, and scrolling is how the sheet closes.
  const atRest = () =>
    expect(async () => {
      const now = await tops();
      await page.waitForTimeout(300);
      expect(await tops()).toEqual(now);
    }).toPass();
  await expect(layers.getByRole("checkbox", { name: "용도지역" })).toBeVisible();
  await atRest();
  await layers.getByText("실거래 값", { exact: true }).click();
  await atRest();
  await layers.getByRole("button", { name: "토지", exact: true }).click();
  await layers.getByRole("button", { name: "상가·업무", exact: true }).click();
  await atRest();
  const before = await tops();
  const answered = ["regions?kind=factory", "regions?kind=land", "regions?kind=commercial", "/cells/"].map((asked) =>
    page.waitForResponse((response) => response.url().includes(asked)),
  );
  answer();
  await Promise.all(answered);
  await atRest();
  expect(await tops()).toEqual(before);
});
