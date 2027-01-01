import { fireEvent, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { renderFound } from "@/tests/parcel-panel";
import { parcel, type Said } from "@/tests/parcels";

// Made-up counts of a 시·도 there is none of.
vi.mock("./measured-accuracy.json", () => ({
  default: {
    regions: {
      "99": {
        real_transaction_industrial_trade: {
          linked: { known: 1000, right: 946 },
          sole: { known: 499, right: 499 },
          candidate: { known: 1000, right: 900 },
        },
        real_transaction_commercial_trade: { linked: { known: 500, right: 500 } },
      },
    },
  },
}));

type Deals = Exclude<Said["deals"], string | undefined>;
type Deal = NonNullable<Deals["records"]>[number];
/** The parcel's own, of which `omitted` older ones are left out. */
const trades = (records: readonly Deal[], omitted = 0) =>
  renderFound("trades", parcel({ deals: { records, total: records.length + omitted } }));

describe("a parcel's deals", () => {
  it("counts the parcel's own", () => {
    const deal = {
      dataset_slug: "real_transaction_industrial_trade" as const,
      deal_date: "2098-02-01",
      deal_amount_10k_krw: 52300,
      cancelled: false,
      placed: "exact" as const,
      building_area_m2: 84.97,
      building_area_kind: "exclusive" as const,
    };
    trades([deal]);
    expect(screen.getByText("이 땅의 거래 1건")).toBeTruthy();
    expect(screen.getByText("5억 2,300만")).toBeTruthy();
    expect(screen.queryByText(/실거래가 공개시스템/)).toBeNull();
  });

  it("says what was sold and how big in the words the deals of the 법정동 use", () => {
    const deal = {
      dataset_slug: "real_transaction_industrial_trade" as const,
      deal_amount_10k_krw: 52300,
      cancelled: false,
      placed: "exact" as const,
      building_area_m2: 330.5,
      floor: "4",
      build_year: 2090,
    };
    trades([
      { ...deal, deal_date: "2098-02-01", building_area_kind: "exclusive_or_total_floor" as const },
      {
        ...deal,
        deal_date: "2098-01-05",
        building_area_kind: "exclusive" as const,
        land_area_m2: 90,
        land_area_kind: "plottage",
      },
    ]);
    expect(screen.getByText("공장·창고 · 건물 330.5㎡ · 4층 · 2090년")).toBeTruthy();
    expect(screen.getByText("공장·창고 · 땅 90㎡ · 전용 330.5㎡ · 4층 · 2090년")).toBeTruthy();
    expect(screen.queryByText(/위치 추정/)).toBeNull();
  });

  it("calls a deposit with a rent of 0 전세", () => {
    const rent = {
      dataset_slug: "real_transaction_officetel_rent" as const,
      placed: "exact" as const,
      cancelled: false,
    };
    trades([
      { ...rent, deal_date: "2098-02-01", deposit_10k_krw: 6500, monthly_rent_10k_krw: 0 },
      { ...rent, deal_date: "2098-01-05", deposit_10k_krw: 500, monthly_rent_10k_krw: 45 },
    ]);
    expect(screen.getByText("전세 6,500만")).toBeTruthy();
    expect(screen.getByText("보증금 500만 · 월세 45만")).toBeTruthy();
  });

  const masked = {
    dataset_slug: "real_transaction_industrial_trade" as const,
    deal_date: "2098-02-01",
    deal_amount_10k_krw: 52300,

    cancelled: false,
  };

  it("says a masked lot settled on the parcel is placed by inference, and names its bundle's parcels", () => {
    trades([
      {
        ...masked,
        placed: "linked" as const,
        place_lots: ["9999900000103000001", "9999900000103000002"],
      },
    ]);
    expect(screen.getByText("이 땅의 거래 1건 (위치 추정 1건)")).toBeVisible();
    expect(screen.getByText("위치 추정 · 정확도 94%")).toBeVisible();
    expect(screen.getByText(/^위치 추정은 지번 일부가 가려진/)).toBeVisible();
    expect(screen.getByText(/^정확도는 같은 시·도의 같은 종류 거래로 쟀어요/)).toBeVisible();
    expect(screen.getByText("함께 거래된 필지 300-1, 300-2")).toBeVisible();
    expect(screen.queryByText(/이 땅일 수도 있는/)).toBeNull();
  });

  it.each([
    ["never says it is always right", "commercial", "linked", "위치 추정 · 정확도 99%"],
    ["says no rate of a few", "industrial", "sole", "위치 추정"],
    ["says no rate of a kind not measured there", "detached_house", "linked", "위치 추정"],
  ] as const)("%s", (_what, kind, placed, says) => {
    trades([
      {
        ...masked,
        dataset_slug: `real_transaction_${kind}_trade` as const,
        placed,
      },
    ]);
    expect(screen.getByText(says)).toBeVisible();
    expect(screen.queryAllByText(/^정확도는/)).toHaveLength(says.includes("%") ? 1 : 0);
  });

  it("counts a masked lot that could be no other parcel, and says nothing measured how often a 토지 deal is right", () => {
    trades([
      {
        ...masked,
        dataset_slug: "real_transaction_land_trade" as const,
        placed: "sole" as const,
      },
    ]);
    expect(screen.getByText("이 땅의 거래 1건 (위치 추정 1건)")).toBeVisible();
    expect(screen.getByText("위치 추정")).toBeVisible();
    expect(screen.getByText("토지 거래는 얼마나 맞는지 아직 재지 못했어요.")).toBeVisible();
    expect(screen.queryByText(/이 땅일 수도 있는/)).toBeNull();
  });

  it("does not call a masked lot that may be another parcel's this parcel's", () => {
    trades([
      { ...masked, placed: "candidate" as const },
      {
        ...masked,
        dataset_slug: "real_transaction_land_trade" as const,
        placed: "candidate" as const,
        place_candidate_count: 7,
      },
      {
        ...masked,
        placed: "candidate" as const,
        place_candidate_count: 1,
      },
    ]);
    expect(screen.getByText("이 땅의 거래 0건")).toBeVisible();
    expect(screen.getByText("이 땅으로 이어진 실거래가 없어요")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: /이 땅일 수도 있는 거래 3건/ }));
    expect(screen.getByText("후보 7곳 중 하나")).toBeVisible();
    expect(screen.getAllByText("후보")).toHaveLength(2);
    expect(screen.queryByText(/위치 추정|정확도/)).toBeNull();
    expect(screen.getByText("토지 거래는 얼마나 맞는지 아직 재지 못했어요.")).toBeVisible();
  });

  it("does not count the old deals the document leaves out, which may be another parcel's", () => {
    const candidate = {
      ...masked,
      placed: "candidate" as const,
      place_candidate_count: 3,
    };
    trades([{ ...masked, placed: "exact" as const }, candidate], 2100);
    expect(screen.getByText("이 땅의 거래 1건 이상")).toBeVisible();
    expect(screen.getByText("오래된 거래 2100건은 싣지 않았어요")).toBeVisible();
  });
});
