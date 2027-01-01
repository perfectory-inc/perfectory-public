import { fireEvent, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { answerOf } from "@/tests/documents";
import {
  type Fetcher,
  folded,
  folds,
  opened,
  renderFound,
  renderParcel,
} from "@/tests/parcel-panel";
import { PLACE, PNU, parcel, type Said } from "@/tests/parcels";
import { press } from "@/tests/show";

/** The panel names itself; the parcel's own name is the heading under it. */
const name = () => screen.getAllByRole("heading", { level: 2 })[1];

describe("the parcel panel", () => {
  it("is called by its town and lot, its region above them", () => {
    renderFound(
      "parcel",
      parcel({}, { address: { region: "가가시 나나구 다다동", lot: "산 12-3" } }),
    );
    expect(screen.getByRole("region", { name: "필지" })).toBeVisible();
    expect(name()).toHaveTextContent(/^다다동 산 12-3$/);
    // The region above is not said twice.
    expect(screen.getByText("가가시 나나구")).toBeVisible();
  });

  it("leaves out the region the answer does not name, and never shows its code", () => {
    renderParcel(parcel());
    expect(name()).toHaveTextContent(/^12-3$/);
    expect(name()?.parentElement).toHaveTextContent(/^12-3$/);
  });

  it("folds the public record, only what there is of it", () => {
    renderParcel(parcel({ buildings: "not_yet", land_use_plan: "withheld" }));
    expect(folded()).toEqual(["땅"]);
    expect(folds()[0]?.[1]).toBe("펼쳐서 보기");
  });

  it("says what it could not read by name, and reads that again when asked", async () => {
    let broken = true;
    renderParcel(parcel(), {
      nearby: undefined,
      fetcher: async (url) =>
        broken || !url.includes("/nearby")
          ? new Response(null, { status: url.includes("/nearby") ? 503 : 404 })
          : Response.json(answerOf("Nearby")),
    });
    expect(await screen.findByText(/^불러오지 못한 것: 주변/)).toBeVisible();
    broken = false;
    press("다시 불러오기");
    await expect.poll(() => screen.queryByText(/불러오지 못한 것/)).toBeNull();
  });

  it("names what its sources hold and does not give out now, which would read as none", () => {
    renderParcel(parcel({ ownership: "withheld", public_auction: "withheld", deals: "not_yet" }));
    expect(screen.getByText("지금 볼 수 없는 자료: 소유, 공매")).toBeVisible();
  });

  const TOWN = {
    kind: "factory",
    regions: [{ legal_dong_code: PNU.slice(0, 10), name: "가람시 새벽면" }],
    regions_partial: false,
    years: [2095, 2096, 2097, 2098].map((year) => ({
      year,
      deal_count: 9,
      whole_price: { deal_count: 9, median_10k_krw_per_m2: 50 },
      whole_price_by_building: { deal_count: 9, median_10k_krw_per_m2: 60 },
      unit_price: { deal_count: 9, median_10k_krw_per_m2: 100 },
    })),
    zones: { from: "2096-01-01", to: "2098-12-31", groups: [] },
    deals: [
      { deal_date: "2097-03-02", deal_amount_10k_krw: 8000, legal_dong_code: PNU.slice(0, 10) },
    ],
  };
  const register = { land_category: "공장용지", area_m2: 330.5 };
  const factory = parcel({ land_register: register });
  const unit = {
    dataset_slug: "real_transaction_industrial_trade",
    placed: "exact",
    deal_date: "2098-02-01",
    deal_amount_10k_krw: 52300,
    building_area_m2: 500,
    sold: "unit",
    price_basis: "building",
    price_10k_krw_per_m2: 104.6,
  } as const;
  const whole = {
    ...unit,
    land_area_m2: 330.5,
    sold: "whole",
    price_basis: "land",
    price_10k_krw_per_m2: 158.25,
  } as const;
  type Deal = NonNullable<Exclude<Said["deals"], string | undefined>["records"]>[number];
  const sold = (...records: Deal[]) =>
    parcel({ land_register: register, deals: { records, total: records.length } });
  const around: Fetcher = async (url) =>
    url.includes("/v1/deals") ? Response.json(TOWN) : new Response(null, { status: 404 });

  it("sets the parcel's own deals on its 법정동's years, by the building and uncompared when they give no land, and opens them all", async () => {
    renderParcel(sold(unit), { fetcher: around });
    expect(await screen.findByText("건물 3.3㎡당 346만")).toBeVisible();
    expect(await screen.findByRole("radio", { name: "호실" })).toBeChecked();
    expect(document.querySelectorAll(".line-chart__dot")).toHaveLength(1);
    // The parcel's 공시지가 is of land alone: it has no place beside a building's price.
    expect(screen.queryByText("이 땅의 공시지가")).toBeNull();
    expect(screen.getByText("이 땅의 거래 1건")).toBeVisible();
    expect(screen.getByText("5억 2,300만")).toBeVisible();
    press("이 땅과 같은 동의 실거래 모두 보기");
    expect(opened).toEqual([{ kind: "parcel", id: PLACE, view: "trades" }]);
  });

  it("keeps a cancelled deal and one that may be another parcel's out of the count and off the chart, and says equal ones of a day are several", async () => {
    renderParcel(
      sold(
        { ...unit, cancelled: true, deal_amount_10k_krw: 156_900 },
        { ...whole, placed: "candidate" },
        unit,
        unit,
      ),
      { fetcher: around },
    );
    expect(await screen.findByText("이 땅의 거래 2건 · 해제 1건")).toBeVisible();
    expect(screen.getByRole("button", { name: /이 땅일 수도 있는 거래 1건/ })).toBeVisible();
    await expect.poll(() => document.querySelectorAll(".line-chart__dot").length).toBe(1);
    fireEvent.pointerDown(document.querySelector(".line-chart__plot") as Element);
    expect(screen.getByText("5억 2,300만에 거래 · 같은 값 2건")).toBeVisible();
  });

  it("says a deal is placed here by inference wherever it shows it: the count, the chart and the list", async () => {
    renderParcel(sold({ ...whole, placed: "linked" }, unit), { fetcher: around });
    expect(await screen.findByText("이 땅의 거래 2건 (위치 추정 1건)")).toBeVisible();
    expect(screen.getAllByText("위치 추정")).toHaveLength(1);
    expect(await screen.findByText("이 땅의 거래 (위치 추정 포함)")).toBeVisible();
    fireEvent.pointerDown(document.querySelector(".line-chart__plot") as Element);
    expect(screen.getByText("5억 2,300만에 거래 · 위치 추정")).toBeVisible();
    // 호실의 거래는 원천이 지번을 다 적은 것뿐이다.
    fireEvent.click(screen.getByRole("radio", { name: "호실" }));
    expect(screen.getByText("이 땅의 거래")).toBeVisible();
  });

  it("does not count the years before the deals were opened as years without one", async () => {
    const years = [2004, 2005, 2006, 2007, 2008, 2009];
    const land = parcel({
      land_register: register,
      official_price: {
        base_year: 2009,
        base_month: 1,
        price_per_m2: 100_000,
        history: years.map((base_year) => ({ base_year, price_per_m2: 100_000 })),
      },
    });
    const town = { ...TOWN, years: TOWN.years.map((one, at) => ({ ...one, year: 2006 + at })) };
    town.years.splice(1, 1);
    town.years.push({ ...TOWN.years[0], year: 2010 } as (typeof TOWN.years)[number]);
    renderParcel(land, {
      fetcher: async (url) =>
        url.includes("/v1/deals") ? Response.json(town) : new Response(null, { status: 404 }),
    });
    expect(await screen.findByText(/공시지가는 땅만의 값이에요/)).toBeVisible();
    press("표로 보기");
    const counts = screen
      .getAllByRole("rowheader")
      .map((head) => [head.textContent, head.nextSibling?.nextSibling?.textContent]);
    expect(counts.slice(-4)).toEqual([
      ["2007년", "0건"],
      ["2006년", "9건"],
      ["2005년", "-"],
      ["2004년", "-"],
    ]);
    expect(screen.getByText("실거래는 2006년 1월부터 공개돼요.")).toBeVisible();
  });

  it("says a year without a deal had none, from the first year the deals are open", async () => {
    const town = { ...TOWN, years: TOWN.years.map((one, at) => ({ ...one, year: 2008 + at })) };
    renderParcel(factory, {
      fetcher: async (url) =>
        url.includes("/v1/deals") ? Response.json(town) : new Response(null, { status: 404 }),
    });
    fireEvent.click(await screen.findByRole("button", { name: "표로 보기" }));
    const counts = screen
      .getAllByRole("rowheader")
      .map((head) => [head.textContent, head.nextSibling?.nextSibling?.textContent]);
    expect(counts.slice(-3)).toEqual([
      ["2008년", "9건"],
      ["2007년", "0건"],
      ["2006년", "0건"],
    ]);
  });

  it("asks nothing of the 법정동 when the deals are not a factory's", () => {
    const asked: string[] = [];
    renderParcel(sold({ ...unit, dataset_slug: "real_transaction_officetel_trade" }), {
      fetcher: async (url) => {
        asked.push(url);
        return new Response(null, { status: 404 });
      },
    });
    expect(screen.getByText("5억 2,300만")).toBeVisible();
    expect(asked.filter((url) => url.includes("/v1/deals"))).toEqual([]);
  });

  it("shows a factory's or a warehouse's 법정동 when it has no deal of its own", async () => {
    const asked: string[] = [];
    renderParcel(factory, {
      fetcher: async (url) => {
        asked.push(url);
        return around(url);
      },
    });
    expect(await screen.findByText("8,000만")).toBeVisible();
    expect(screen.getByText("같은 동의 거래예요. 이 땅의 거래만은 아니에요.")).toBeVisible();
    expect(asked.filter((url) => url.includes("/v1/deals"))).toEqual([
      expect.stringMatching(
        new RegExp(`/v1/deals\\?kind=factory&legal_dong_code=${PNU.slice(0, 10)}$`),
      ),
    ]);
  });

  it("begins with the parcel's own zoning when it sold, not with the one that sold most", async () => {
    const group = (zone: string, deal_count: number, median_10k_krw_per_m2: number) => ({
      zone,
      deal_count,
      whole_price: { deal_count, median_10k_krw_per_m2 },
      whole_price_by_building: { deal_count: 0 },
    });
    const groups = [group("industrial", 6, 400), group("green", 90, 40)];
    const asked: string[] = [];
    const field = parcel({
      land_register: { land_category: "전" },
      land_use_plan: { main_zone: { zone_code: "UQA220", zone_name: "일반공업지역" } },
    });
    const answer = {
      ...TOWN,
      kind: "land",
      zone: "industrial",
      zones: { ...TOWN.zones, groups },
    };
    renderParcel(field, {
      fetcher: async (url) => {
        if (!url.includes("/v1/deals")) return new Response(null, { status: 404 });
        asked.push(url);
        return Response.json(answer);
      },
    });
    expect(await screen.findByText("땅 3.3㎡당 · 공업지역, 최근 3년")).toBeVisible();
    expect(asked).toHaveLength(1);
  });

  it("shows other land the land sold in its 법정동 in its own zoning, no price of every zoning at once, and shops when asked", async () => {
    const asked: string[] = [];
    const land = {
      ...TOWN,
      kind: "land",
      zones: {
        from: "2096-01-01",
        to: "2098-12-31",
        groups: [
          {
            zone: "planned_management",
            deal_count: 7,
            whole_price: { deal_count: 6, median_10k_krw_per_m2: 40 },
          },
          { zone: "green", deal_count: 3, whole_price: { deal_count: 1 } },
        ],
      },
    };
    const field = parcel({
      land_register: { land_category: "전" },
      land_use_plan: { main_zone: { zone_code: "UQB300", zone_name: "보전관리지역" } },
    });
    const fetcher: Fetcher = async (url) => {
      if (!url.includes("/v1/deals")) return new Response(null, { status: 404 });
      const query = new URL(url).searchParams;
      asked.push(url);
      if (query.get("kind") !== "land") {
        return Response.json({ ...TOWN, kind: "commercial" });
      }
      // The parcel's zoning is asked for by its own words, and the answer says which group they are of.
      const zone = query.has("land_use") ? "other_management" : query.get("zone");
      return Response.json({ ...land, zone });
    };
    renderParcel(field, { fetcher });
    expect(await screen.findByRole("heading", { name: "새벽면 토지 실거래" })).toBeVisible();
    expect(screen.getByRole("radio", { name: "토지" })).toBeChecked();
    expect(asked[0]).toContain(`land_use=${encodeURIComponent("보전관리지역")}`);
    // None of its zoning sold in the last three years: the one that sold most.
    expect(await screen.findByText("땅 3.3㎡당 · 계획관리지역, 최근 3년")).toBeVisible();
    expect(screen.getByText("132만원")).toBeVisible();
    expect(
      screen.getByText(/ · 7건 중 지분 거래와 넓이를 모르는 거래를 뺀 6건으로 냈어요$/),
    ).toBeVisible();
    // The dot is the last year's own middle, not the three years' the large figure says.
    expect(
      screen.getByText(/^파란 점은 2098년 거래의 가운데 값 .*만원이에요\. 위의 132만원은/),
    ).toBeVisible();
    expect(asked.at(-1)).toContain("kind=land&zone=planned_management");

    fireEvent.click(screen.getByRole("button", { name: /용도지역/ }));
    fireEvent.click(screen.getByRole("option", { name: "모두" }));
    expect(await screen.findByText("2098년 거래 9건")).toBeVisible();
    expect(asked.at(-1)).toMatch(/kind=land&legal_dong_code=/);
    expect(document.querySelector(".line-chart__plot")).toBeNull();
    expect(screen.queryByText("132만원")).toBeNull();
    expect(
      screen.getByText("3건 중 지분 거래와 넓이를 모르는 거래를 빼면 1건뿐이라 값을 내지 않았어요"),
    ).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: /계획관리지역.*3.3㎡당 132만원.*7건/ }));
    expect(await screen.findByText("땅 3.3㎡당 · 계획관리지역, 최근 3년")).toBeVisible();

    // Another kind has no zoning to choose.
    fireEvent.click(screen.getByRole("radio", { name: "상가·업무" }));
    expect(await screen.findByText("층과 쓰임에 따라 값이 많이 달라요.")).toBeVisible();
    expect(screen.queryByText(/올랐어요|내렸어요/)).toBeNull();
    expect(screen.queryByRole("button", { name: /용도지역/ })).toBeNull();
    expect(asked.at(-1)).toMatch(/\/v1\/deals\?kind=commercial&legal_dong_code=/);
  });
});
