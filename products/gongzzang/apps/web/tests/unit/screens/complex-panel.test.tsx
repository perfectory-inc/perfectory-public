import { LostReads } from "@perfectory/ui/read";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { type ComplexInfo, ComplexInfoSchema, complexQuery } from "@/lib/api/complexes";
import ComplexPanel from "@/screens/find/complex-panel";
import { words } from "@/tests/show";

vi.mock("@/lib/public-env", () => ({
  env: {
    NEXT_PUBLIC_PARCEL_EDGE_BASE_URL: "https://catalog.example.test",
    NEXT_PUBLIC_PROFILE_EDGE_BASE_URL: "https://profiles.example.test",
    NEXT_PUBLIC_PLATFORM_API_BASE_URL: "https://api.example.test",
  },
}));
vi.mock("@/lib/panel/use-panel-way", () => ({ usePanelWay: () => ({}) }));
vi.mock("next/navigation", () => ({
  useSearchParams: () => new URLSearchParams(),
  usePathname: () => "/listings",
  useRouter: () => ({ push: () => {} }),
}));

const COMPLEX_ID = "7df3859c-1e0a-51fa-8b7d-9a1c2e3f4a5b";

// No answer yet for what the panel asks on its own: a test that reads it answers it.
beforeEach(() => vi.stubGlobal("fetch", () => new Promise(() => {})));
afterEach(() => vi.unstubAllGlobals());

/** Through the schema, as production does: a test cannot assert a shape the API layer would never produce. */
function complexInfo(overrides: Record<string, unknown> = {}): ComplexInfo {
  return ComplexInfoSchema.parse({
    lakehouse_complex_id: COMPLEX_ID,
    official_complex_code: "999010",
    name: "가가산업단지",
    kind: "national",
    area_m2: 12_345_678,
    ...overrides,
  });
}

function show(data: ComplexInfo): HTMLElement {
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  client.setQueryData(complexQuery(COMPLEX_ID).queryKey, data);
  render(
    <NextIntlClientProvider locale="ko" messages={words}>
      <QueryClientProvider client={client}>
        <LostReads>
          <ComplexPanel id={COMPLEX_ID} />
        </LostReads>
      </QueryClientProvider>
    </NextIntlClientProvider>,
  );
  return screen.getAllByRole("region")[0] as HTMLElement;
}
const part = (name: string) =>
  screen.getByRole("heading", { name }).closest("section") as HTMLElement;

describe("the complex panel", () => {
  it("leads with what the complex is and where it is", () => {
    const panel = show(
      complexInfo({ address_text: "가가시 나나구", development_stage: "site_completed" }),
    );
    expect(panel).toHaveAccessibleName("국가산업단지");
    expect(screen.getByRole("heading", { name: "가가산업단지" })).toBeVisible();
    expect(screen.getByText("가가시 나나구")).toBeVisible();
    expect(screen.getByText("조성완료")).toBeVisible();
  });

  it("omits the row entirely for a column the source did not state", () => {
    show(complexInfo({ management_agency_name: "   " }));
    for (const row of ["준공일", "착공일", "관리기관", "개발 방식"]) {
      expect(screen.queryByText(row)).toBeNull();
    }
  });

  it("renders zero progress, because not-started is an answer", () => {
    show(complexInfo({ development_progress_percent: "0.00" }));
    expect(screen.getByText("조성률")).toBeVisible();
    expect(screen.getByText("0%")).toBeVisible();
  });

  it("shows a wire value it has no Korean label for rather than a message key", () => {
    show(complexInfo({ lot_sales_status: "some_future_value" }));
    expect(screen.getByText("some_future_value")).toBeVisible();
  });

  it("puts the long free text below the short facts, and the industries under their own title", () => {
    show(
      complexInfo({
        designated_date: "1977-03-07",
        development_purpose_raw: "공업 재배치",
        invited_industries_raw: "기계, 전기전자",
      }),
    );
    expect(part("단지 정보").textContent).toMatch(/1977\.03\.07.*공업 재배치/);
    expect(within(part("업종")).getByText("기계, 전기전자")).toBeVisible();
  });
});

describe("what a complex's notices state", () => {
  const SHA = "a".repeat(64);
  const AT_PUBLISHER = "https://notices.example.test/99001";
  const notice = {
    notice_title: "합성 산업단지계획 변경 고시",
    notice_number: "합성시 고시 제2099-1호",
    notice_date: "2099-01-01",
    url: AT_PUBLISHER,
  };
  const excerpt = (first_page: number, last_page: number) => ({
    sha256: SHA,
    first_page,
    last_page,
  });
  const facts = () => ({
    table: "gold.industrial_complex_document_fact",
    iceberg_snapshot_id: "999990000000000001",
    run_id: "20991231T000000Z",
    kinds: {
      land_use: {
        standing: "official",
        total_m2: 125801.5,
        notice,
        rows: [
          { label: "산업시설용지", area_m2: 123456, ratio_pct: 61.5 },
          { label: "도로", parent: "공공시설용지", area_m2: 2345.5, ratio_pct: null },
        ],
        excerpt: excerpt(4, 5),
      },
      industries: { notice, excerpt: { ...excerpt(4, 7), pages: [4, 5, 7] } },
    },
  });
  const INCOMPLETE =
    "업종이나 입주제한 내용이 일부 빠져 있을 수 있어요. 계약 전에 고시 전체를 확인하세요.";
  const NO_PAGES = "업종이 적힌 쪽을 따로 보여 드리지 못해요. 계약 전에 고시 전체를 확인하세요.";
  const PAGES = `https://catalog.example.test/media/display/sha256/${SHA}.pdf`;

  it("labels what the notices state as read by machine and opens the pages it stands on", () => {
    show(complexInfo({ document_facts: facts() }));
    const plan = within(part("토지이용계획"));
    expect(plan.getByText("고시문에서 자동으로 읽음")).toBeVisible();
    expect(plan.getByText("산업시설용지")).toBeVisible();
    expect(plan.getByText("공공시설용지 · 도로")).toBeVisible();
    expect(plan.getByText("123,456㎡")).toBeVisible();
    expect(plan.getByText("61.5%")).toBeVisible();
    expect(plan.getByRole("row", { name: /^합계 125,801\.5㎡/ })).toBeVisible();
    expect(
      plan.getByRole("link", { name: /^고시 원문 가운데 토지이용계획이 적힌 쪽 · 4–5쪽/ }),
    ).toHaveAttribute("href", PAGES);
    const industries = within(part("업종"));
    expect(industries.getByRole("heading", { name: "고시에 적힌 유치업종" })).toBeVisible();
    expect(industries.getByText(INCOMPLETE)).toBeVisible();
    expect(industries.queryByText(/찾지 못했어요/)).toBeNull();
    expect(industries.getByText("떨어져 있는 쪽을 한 파일로 모았어요.")).toBeVisible();
    expect(plan.queryByText(/한 파일로 모았어요/)).toBeNull();
    expect(
      industries.getByRole("link", { name: /^고시 원문 가운데 업종이 적힌 쪽 · 4–5, 7쪽/ }),
    ).toHaveAttribute("href", PAGES);
    expect(industries.getByText("합성 산업단지계획 변경 고시")).toBeVisible();
    expect(industries.getByText("합성시 고시 제2099-1호 · 2099.01.01")).toBeVisible();
    expect(plan.getByText(/전체는 원문에서 확인하세요/)).toBeVisible();
    expect(industries.queryByText(/전체는 원문에서 확인하세요/)).toBeNull();
    expect(industries.getByRole("link", { name: /고시 전체 보기/ })).toHaveAttribute(
      "href",
      AT_PUBLISHER,
    );
  });

  it("opens no page of an excerpt that does not say which pages it holds", () => {
    const { kinds, ...read } = facts();
    const industries = { notice, excerpt: excerpt(7, 7) };
    show(complexInfo({ document_facts: { ...read, kinds: { ...kinds, industries } } }));
    expect(within(part("업종")).getByRole("link")).toHaveAttribute("href", AT_PUBLISHER);
    expect(within(part("업종")).getByText(NO_PAGES)).toBeVisible();
  });

  it("has no column of ratios where the notice gives none", () => {
    const { kinds, ...read } = facts();
    const rows = kinds.land_use.rows.map((row) => ({ ...row, ratio_pct: null }));
    const land_use = { ...kinds.land_use, rows };
    show(complexInfo({ document_facts: { ...read, kinds: { land_use } } }));
    const plan = within(part("토지이용계획"));
    expect(plan.getAllByRole("columnheader").map((head) => head.textContent)).toEqual([
      "용지",
      "면적",
    ]);
  });

  it("does not take a lone dash for the industries the register states", () => {
    show(complexInfo({ invited_industries_raw: "-" }));
    expect(within(part("업종")).queryByText("-")).toBeNull();
  });

  const zonesOf = (notice_number: string) => ({
    standing: "official",
    plan: "management_plan",
    total_m2: 125801.5,
    notice: { ...notice, notice_number, notice_date: "2099-08-01" },
    rows: [{ label: "산업시설구역", area_m2: 125801.5, ratio_pct: 100 }],
    excerpt: excerpt(2, 2),
  });

  it("puts the zones under the land use plan as a table of its own with its own notice", () => {
    const { kinds, ...read } = facts();
    const management_zones = zonesOf("합성시 고시 제2099-8호");
    show(complexInfo({ document_facts: { ...read, kinds: { ...kinds, management_zones } } }));
    const [plan, zones] = [part("토지이용계획"), part("용도별 구역")];
    expect(plan.compareDocumentPosition(zones)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
    expect(plan.textContent).toContain("합성시 고시 제2099-1호 · 2099.01.01");
    expect(plan.textContent).not.toContain("산업시설구역");
    expect(zones.textContent).toContain("합성시 고시 제2099-8호 · 2099.08.01");
    expect(zones.textContent).not.toContain("산업시설용지");
    for (const tab of ["토지이용계획", "용도별 구역"]) {
      expect(screen.getByRole("button", { name: tab })).toBeVisible();
    }
  });

  it("says the zones of a management plan are not the lots of a land use plan", () => {
    const { kinds, ...read } = facts();
    const { industries } = kinds;
    const management_zones = zonesOf("합성시 고시 제2099-8호");
    show(complexInfo({ document_facts: { ...read, kinds: { industries, management_zones } } }));
    const said = within(part("용도별 구역"));
    expect(said.getByRole("columnheader", { name: "구역" })).toBeVisible();
    expect(said.getByText("산업시설구역")).toBeVisible();
    expect(said.getByText(/^관리기본계획의 구역이에요/)).toBeVisible();
    expect(said.getByRole("link", { name: /용도별 구역이 적힌 쪽/ })).toBeVisible();
    expect(screen.queryByRole("heading", { name: "토지이용계획" })).toBeNull();
  });

  it("names both total areas while a notice is ahead of the official register", () => {
    const ahead = facts();
    Object.assign(ahead.kinds.land_use, {
      standing: "newer_than_official",
      register: { area_m2: 120000, as_of: "2098-06-01" },
    });
    show(complexInfo({ document_facts: ahead }));
    const { textContent } = part("토지이용계획");
    expect(textContent, "said once, beside the register's").not.toContain("합계");
    expect(textContent).toContain(
      "합성시 고시 제2099-1호(2099.01.01) 기준이에요. 공식 장부에는 아직 반영되지 않았어요.",
    );
    expect(textContent).toContain("고시의 전체 면적 (2099.01.01)125,801.5㎡");
    expect(textContent).toContain("공식 장부의 전체 면적 (2098.06.01)120,000㎡");
  });

  it("names the notice of a table it could not read, or of a page not shown, and opens no page of it", () => {
    show(
      complexInfo({
        document_facts: {
          ...facts(),
          kinds: { land_use: { standing: "unread", notice, rows: [] }, industries: { notice } },
        },
      }),
    );
    expect(within(part("토지이용계획")).getByText("못 읽음")).toBeVisible();
    expect(within(part("업종")).getByText(NO_PAGES)).toBeVisible();
    for (const name of ["토지이용계획", "업종"]) {
      const said = within(part(name));
      expect(said.getByText("합성시 고시 제2099-1호 · 2099.01.01")).toBeVisible();
      expect(said.getByRole("link")).toHaveAttribute("href", AT_PUBLISHER);
    }
  });

  it.each([
    ["industries", "업종", "토지이용계획", /업종이 바뀌었는지.*업종이 적힌 쪽/],
    ["land_use", "토지이용계획", "업종", /면적이 바뀌었는지.*123,456㎡.*토지이용계획이 적힌 쪽/],
  ] as const)(
    "names a newer notice of %s it could not read before what the older one states",
    (kind, name, other, order) => {
      const { kinds, ...read } = facts();
      const newer_unread_notice = {
        notice_title: "합성 산업단지계획 새 고시",
        notice_number: "합성시 고시 제2099-9호",
        notice_date: "2099-09-01",
        url: "https://notices.example.test/99009",
        because: "unread",
      };
      const stated = { ...kinds, [kind]: { ...kinds[kind], newer_unread_notice } };
      show(complexInfo({ document_facts: { ...read, kinds: stated } }));
      const said = part(name);
      expect(said.textContent).toMatch(order);
      expect(said.textContent).toMatch(
        /더 새 고시가 있어요.*합성 산업단지계획 새 고시.*제2099-9호 · 2099\.09\.01.*제2099-1호 · 2099\.01\.01/,
      );
      expect(within(said).getByRole("link", { name: /새 고시 보기/ })).toHaveAttribute(
        "href",
        newer_unread_notice.url,
      );
      expect(part(other).textContent).not.toContain("더 새 고시");
    },
  );

  it("opens nothing for a newer notice whose page at its publisher is not known", () => {
    const { kinds, ...read } = facts();
    const newer_unread_notice = {
      notice_title: "합성 산업단지계획 새 고시",
      url: null,
      because: "unread",
    };
    const land_use = { ...kinds.land_use, newer_unread_notice };
    show(complexInfo({ document_facts: { ...read, kinds: { land_use } } }));
    const said = within(part("토지이용계획"));
    expect(said.getByText("합성 산업단지계획 새 고시")).toBeVisible();
    expect(said.queryByRole("link", { name: /새 고시 보기/ })).toBeNull();
  });

  it.each([
    ["other_area", /새 고시에 적힌 면적이 이 단지의 면적과 달라서/],
    ["some_future_reason", /^아래에는 그 전 고시를 보여 드려요/],
  ])("does not say a newer notice was unread when the reason is %s", (because, why) => {
    const { kinds, ...read } = facts();
    const land_use = { ...kinds.land_use, newer_unread_notice: { ...notice, because } };
    show(complexInfo({ document_facts: { ...read, kinds: { land_use } } }));
    const said = within(part("토지이용계획"));
    expect(said.getByText("더 새 고시가 있어요")).toBeVisible();
    expect(said.getByText(why)).toBeVisible();
    expect(said.queryByText(/읽지 못해서/)).toBeNull();
  });

  it("says the date of a notice is not known rather than leave it out", () => {
    const { kinds, ...read } = facts();
    const industries = { ...kinds.industries, notice: { ...notice, notice_date: null } };
    show(complexInfo({ document_facts: { ...read, kinds: { ...kinds, industries } } }));
    expect(
      within(part("업종")).getByText("합성시 고시 제2099-1호 · 고시 날짜를 알 수 없어요"),
    ).toBeVisible();
  });

  const unread = { land_use: { standing: "unread", notice, rows: [] } };
  it.each([
    ["were not found once its notices were read", { ...facts(), kinds: unread }, 1],
    ["are at the publisher while its notices are not read", undefined, 0],
  ])("says the industries %s", (_, document_facts, said) => {
    show(complexInfo({ document_facts }));
    const industries = within(part("업종"));
    expect(industries.queryAllByText("고시에서 업종을 찾지 못했어요.")).toHaveLength(said);
    expect(industries.queryAllByRole("heading", { name: "고시에 적힌 유치업종" })).toHaveLength(
      said,
    );
    expect(industries.queryByText(INCOMPLETE)).toBeNull();
    expect(industries.getByRole("link", { name: /이 단지 보기/ })).toHaveAttribute(
      "href",
      "https://www.industryland.or.kr/il/danji/det/999010",
    );
  });
});

describe("the listings in a complex", () => {
  const answer = (items: unknown[], count: number) => {
    const asked = vi.fn(async (address: string | URL | Request) => {
      const url = String(address instanceof Request ? address.url : address);
      if (url.includes("/listings/count"))
        return Response.json({ count, more: false, locked_count: 0 });
      if (url.includes("/listings")) return Response.json({ items, next_page_token: null });
      return Response.json({ regions: [], years: [], deals: [] });
    });
    vi.stubGlobal("fetch", asked);
    return () => asked.mock.calls.map(([address]) => decodeURIComponent(String(address)));
  };

  it("asks for those in every part, and says so when there are none", async () => {
    const asked = answer([], 0);
    show(complexInfo({ part_complex_ids: ["part-2"] }));
    expect(await screen.findByText("지금 나온 매물이 없어요")).toBeVisible();
    expect(screen.getByRole("heading", { name: "단지 안 매물 0개" })).toBeVisible();
    expect(asked().some((url) => url.includes(`["${COMPLEX_ID}","part-2"]`))).toBe(true);
    fireEvent.click(screen.getByRole("radio", { name: "임대" }));
    expect(await screen.findByText("지금 나온 임대 매물이 없어요")).toBeVisible();
  });

  it("says a failed read failed, and asks again when pressed", async () => {
    vi.stubGlobal("fetch", async () => new Response(null, { status: 503 }));
    show(complexInfo());
    const listed = within(part("단지 안 매물"));
    expect(await listed.findByText("불러오지 못했어요")).toBeVisible();
    answer([], 0);
    fireEvent.click(listed.getByRole("button", { name: "다시 불러오기" }));
    expect(await screen.findByText("지금 나온 매물이 없어요")).toBeVisible();
  });
});

describe("what factories near a complex sold for", () => {
  const region = { legal_dong_code: "9999900501", name: "가상동" };
  const answer = (body: unknown) => {
    const asked = vi.fn(async (_: URL) => Response.json(body));
    const waiting = new Promise<Response>(() => {});
    // What the listings answer is not what this looks at.
    vi.stubGlobal("fetch", (address: URL | string | Request) =>
      address instanceof URL ? asked(address) : waiting,
    );
    return asked;
  };

  it("asks for every part of the complex, and says whose deals they are", async () => {
    const asked = answer({
      kind: "factory",
      as_of: "2099-03-09",
      regions: [region, { legal_dong_code: "9999900502", name: "나상동" }],
      years: [2096, 2097, 2098, 2099].map((year) => ({
        year,
        deal_count: 9,
        whole_price: { deal_count: 9, median_10k_krw_per_m2: 100 * (year - 2095) },
        whole_price_by_building: { deal_count: 9, median_10k_krw_per_m2: 60 },
        unit_price: { deal_count: 0 },
      })),
      deals: [
        {
          legal_dong_code: "9999900501",
          deal_date: "2099-03-02",
          deal_amount_10k_krw: 250_000,
          land_area_m2: 1000,
          building_area_m2: null,
          land_use: null,
          building_type: "일반",
          share_dealing_type: "지분",
          sold: "share",
          price_basis: "land",
          price_10k_krw_per_m2: 250,
        },
        {
          legal_dong_code: "9999900501",
          deal_date: "2099-03-01",
          deal_amount_10k_krw: 260_000,
          land_area_m2: 1040,
          building_area_m2: 2080,
          building_type: "일반",
          sold: "whole",
          price_basis: "land",
          price_10k_krw_per_m2: 250,
        },
      ],
    });
    show(complexInfo({ part_complex_ids: ["part-2"] }));
    expect(
      await screen.findByText("단지가 걸친 동의 거래예요. 단지 밖 거래도 들어 있어요."),
    ).toBeVisible();
    const deals = within(part("가상동·나상동 공장 실거래"));
    expect(asked.mock.calls[0]?.[0].searchParams.get("complex_ids")).toBe(`${COMPLEX_ID},part-2`);
    expect(deals.getByText("1,322만원")).toBeVisible();
    expect(deals.getByText("건물 3.3㎡당 198만원")).toBeVisible();
    expect(deals.getByText("2096년보다 300% 올랐어요")).toBeVisible();
    expect(deals.getByText("3월 9일까지의 자료예요")).toBeVisible();
    expect(deals.getByText("땅 1,000㎡", { exact: false })).toBeVisible();
    expect(deals.getByText("땅 3.3㎡당 826만 · 동보다 37% 낮아요")).toBeVisible();
    expect(deals.getByText("건물 3.3㎡당 413만")).toBeVisible();
    // 지분은 가운데 값에 들지 않아 견주지 않아요.
    expect(deals.getByText("땅 3.3㎡당 826만")).toBeVisible();

    const years = deals.getByRole("slider");
    fireEvent.change(years, { target: { value: "1" } });
    expect(deals.getByText("땅 3.3㎡당 · 2097년 동의 가운데 값")).toBeVisible();
    expect(years).toHaveAttribute(
      "aria-valuetext",
      "2097년 동의 가운데 값, 661만, 건물 3.3㎡당 198만원, 거래 9건",
    );
    fireEvent.click(deals.getByRole("button", { name: "표로 보기" }));
    const heads = deals.getAllByRole("rowheader").map(({ textContent }) => textContent);
    expect(heads.slice(0, 4)).toEqual(["2099년", "2098년", "2097년", "2096년"]);
    expect(deals.getByText("25억")).toBeVisible();
    expect(deals.getByText("지분")).toBeVisible();
  });

  const yearly = (first: number) =>
    [2096, 2097, 2098, 2099].map((year, at) => ({
      year,
      deal_count: 9,
      whole_price: { deal_count: 9, median_10k_krw_per_m2: first * (at + 1) },
      whole_price_by_building: { deal_count: 0 },
      unit_price: { deal_count: 0 },
    }));
  const deal = (deal_date: string) => ({
    legal_dong_code: "9999900501",
    deal_date,
    deal_amount_10k_krw: 100_000,
    land_area_m2: 1000,
    building_type: "일반",
    share_dealing_type: null,
    sold: "whole",
    price_basis: "land",
    price_10k_krw_per_m2: 100,
  });
  const inside = {
    deal_count: 36,
    years: yearly(100),
    deals: [deal("2099-03-02")],
    boundary_only_count: 4,
    unknown_place_count: 1200,
    undrawn_complex_ids: [COMPLEX_ID, "part-3"],
  };
  const both = {
    kind: "factory",
    regions: [region],
    years: yearly(200),
    deals: [deal("2099-05-06")],
    zones: { groups: [] },
  };

  it("leads with what sold inside the complex, says what that leaves out, and turns to the whole 동", async () => {
    answer({ ...both, inside });
    show(complexInfo({ part_complex_ids: ["part-2", "part-3"] }));
    const deals = within(
      (await screen.findByRole("heading", { name: "이 단지 안 공장 실거래" })).closest(
        "section",
      ) as HTMLElement,
    );
    expect(screen.getByText("단지 안 공장 실거래")).toBeVisible();
    expect(deals.getByText("이 단지 안 거래 36건")).toBeVisible();
    expect(
      deals.getByText("지도에서는 단지 안으로 보이지만 정부 기록이 없는 거래 4건"),
    ).toBeVisible();
    expect(deals.getByText("단지 안인지 알 수 없는 거래 1,200건은 세지 않았어요")).toBeVisible();
    // The complex itself has no boundary where its parts do.
    expect(deals.getByText("지도에 경계가 없는 구역 1곳의 거래는 들어 있지 않아요")).toBeVisible();
    expect(deals.getByText("땅 3.3㎡당 · 2099년 단지 안 가운데 값")).toBeVisible();
    expect(deals.getByText("1,322만원")).toBeVisible();
    expect(deals.getByText("2099.03.02")).toBeVisible();
    expect(deals.getByText(/· 단지보다 75% 낮아요/)).toBeVisible();

    fireEvent.click(deals.getByRole("radio", { name: "동 전체" }));
    expect(screen.getByRole("heading", { name: "가상동 공장 실거래" })).toBeVisible();
    expect(deals.getByText("단지가 걸친 동의 거래예요. 단지 밖 거래도 들어 있어요.")).toBeVisible();
    expect(deals.queryByText("이 단지 안 거래 36건")).toBeNull();
    expect(deals.getByText("2,645만원")).toBeVisible();
    expect(deals.getByText("2099.05.06")).toBeVisible();
  });

  it("marks the deals inside whose lot the source masks, and none of the 동's, of which it says no place", async () => {
    const deals = ["5**", "5-1"].map((jibun_raw) => ({ ...deal("2099-03-02"), jibun_raw }));
    answer({ ...both, deals, inside: { ...inside, deals } });
    show(complexInfo());
    expect(await screen.findByText("위치 추정")).toBeVisible();
    fireEvent.click(screen.getByRole("radio", { name: "동 전체" }));
    expect(screen.getAllByText("2099.03.02")).toHaveLength(2);
    expect(screen.queryByText("위치 추정")).toBeNull();
  });

  it("opens on the 동 where nothing is known to have sold inside, and can still be asked", async () => {
    answer({ ...both, inside: { ...inside, deal_count: 0, years: [], deals: [] } });
    show(complexInfo());
    expect(await screen.findByRole("heading", { name: "가상동 공장 실거래" })).toBeVisible();
    fireEvent.click(screen.getByRole("radio", { name: "단지 안" }));
    // 자리를 모르는 거래가 있으니 없다고 하지 않아요.
    expect(screen.getByText("단지 안으로 확인된 거래가 아직 없어요")).toBeVisible();
    expect(screen.getByText("단지 안인지 알 수 없는 거래 1,200건은 세지 않았어요")).toBeVisible();
    expect(screen.queryByText("이 단지 안에서 신고된 공장이나 창고 거래가 없어요")).toBeNull();
  });

  it("says the price is of units where only those are known inside", async () => {
    const years = [2097, 2098, 2099].map((year) => ({
      year,
      deal_count: 40,
      whole_price: { deal_count: 0 },
      whole_price_by_building: { deal_count: 0 },
      unit_price: { deal_count: 40, median_10k_krw_per_m2: 300 },
    }));
    const unit = {
      ...deal("2099-03-02"),
      land_area_m2: null,
      building_type: "집합",
      sold: "unit",
      price_basis: "building",
      price_10k_krw_per_m2: null,
    };
    answer({ ...both, inside: { ...inside, years, deals: [unit] } });
    show(complexInfo());
    expect(
      await screen.findByText("호실 거래만의 값이에요. 공장 한 채를 통째로 판 값과는 달라요."),
    ).toBeVisible();
    expect(screen.getByText("호실")).toBeVisible();
    fireEvent.click(screen.getByRole("radio", { name: "동 전체" }));
    expect(screen.queryByText(/호실/)).toBeNull();
  });

  it("does not say an undrawn part is left out where the complex's own boundary may hold it", async () => {
    answer({ ...both, inside: { ...inside, undrawn_complex_ids: ["part-3"] } });
    show(complexInfo({ part_complex_ids: ["part-2", "part-3"] }));
    expect(await screen.findByText("이 단지 안 거래 36건")).toBeVisible();
    expect(screen.queryByText(/경계가 없는 구역/)).toBeNull();
  });

  it("shortens the names of many 동 and says them all when asked", async () => {
    const names = ["가상동", "나상동", "다상동", "라상동"];
    answer({
      regions: names.map((name, at) => ({ legal_dong_code: `999990050${at + 1}`, name })),
      years: [
        {
          year: 2099,
          deal_count: 1,
          whole_price: { deal_count: 0 },
          whole_price_by_building: { deal_count: 0 },
          unit_price: { deal_count: 1 },
        },
      ],
      regions_partial: true,
      deals: [],
    });
    show(complexInfo());
    expect(await screen.findByText("가상동 등 4개 동 공장 실거래")).toBeVisible();
    expect(
      screen.getByText("단지가 걸친 곳 가운데 동을 확인하지 못한 곳이 더 있어요."),
    ).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "동 이름 모두 보기" }));
    expect(screen.getByText(names.join(" · "))).toBeVisible();
  });

  it("says why no price is drawn where too little sold", async () => {
    const none = { deal_count: 2 };
    const few = { year: 2099, deal_count: 2, whole_price: none, whole_price_by_building: none };
    const years = [{ ...few, unit_price: { deal_count: 2 } }];
    answer({ ...both, inside: { ...inside, deal_count: 2, years } });
    show(complexInfo());
    expect(
      await screen.findByText("단지 안 거래가 적어 해마다의 가운데 값은 내지 않았어요."),
    ).toBeVisible();
  });

  it("tells a complex whose 동 is not known from one where nothing sold", async () => {
    answer({ regions: [], years: [], deals: [] });
    show(complexInfo());
    expect(await screen.findByText("이 단지가 있는 동을 아직 확인하지 못했어요")).toBeVisible();
    expect(screen.queryByText(/까지의 자료예요/)).toBeNull();
  });

  it("says nothing sold only where the 동 is known", async () => {
    answer({ as_of: "2099-03-09", regions: [region], years: [], deals: [] });
    show(complexInfo());
    expect(await screen.findByText("신고된 공장이나 창고 거래가 없어요")).toBeVisible();
    expect(screen.getByText("3월 9일까지의 자료예요")).toBeVisible();
  });
});

describe("ComplexInfoSchema", () => {
  it("rejects a response missing a column the card always draws", () => {
    expect(() =>
      ComplexInfoSchema.parse({
        lakehouse_complex_id: COMPLEX_ID,
        official_complex_code: "111010",
        kind: "national",
        area_m2: 1,
      }),
    ).toThrow();
  });

  it("does not pass through a column the schema does not name", () => {
    // The API growing a column must not reach a card until this file admits it. `ComplexInfo` is
    // derived from this schema, so a card reading an undeclared column also fails to type-check —
    // this is the runtime half of the same guard.
    const parsed = ComplexInfoSchema.parse({
      ...complexInfo(),
      secret_internal_column: "should not reach the card",
    }) as Record<string, unknown>;

    expect("secret_internal_column" in parsed).toBe(false);
  });

  it("accepts both spellings of an absent column", () => {
    const absent = ComplexInfoSchema.parse({ ...complexInfo(), development_stage: null });
    expect(absent.development_stage).toBeNull();
    expect(complexInfo().development_stage).toBeUndefined();
  });
});
