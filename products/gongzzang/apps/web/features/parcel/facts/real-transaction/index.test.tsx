import { fireEvent, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { PNU, renderFound } from "@/tests/parcel-panel";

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

describe("a parcel's deals", () => {
  it("counts the parcel's own", () => {
    const deal = {
      dataset_slug: "real_transaction_industrial_trade",
      deal_date: "2098-02-01",
      deal_amount_10k_krw: 52300,
      cancelled: false,
      place_identity_grade: "code_exact",
      building_area_m2: 84.97,
      building_area_kind: "exclusive",
    };
    renderFound("trades", PNU, {
      realTransaction: {
        transactions: [deal],
        transactions_omitted: 0,
      },
    });
    expect(screen.getByText("이 땅의 거래 1건")).toBeTruthy();
    expect(screen.getByText("5억 2,300만")).toBeTruthy();
    expect(screen.queryByText(/실거래가 공개시스템/)).toBeNull();
  });

  it("says what was sold and how big in the words the deals of the 법정동 use", () => {
    const deal = {
      dataset_slug: "real_transaction_industrial_trade",
      deal_amount_10k_krw: 52300,
      cancelled: false,
      place_identity_grade: "code_exact",
      building_area_m2: 330.5,
      floor: "4",
      build_year: 2090,
    };
    renderFound("trades", PNU, {
      realTransaction: {
        transactions: [
          { ...deal, deal_date: "2098-02-01", building_area_kind: "exclusive_or_total_floor" },
          {
            ...deal,
            deal_date: "2098-01-05",
            building_area_kind: "exclusive",
            land_area_m2: 90,
            land_area_kind: "plottage",
          },
        ],
        transactions_omitted: 0,
      },
    });
    expect(screen.getByText("공장·창고 · 건물 330.5㎡ · 4층 · 2090년")).toBeTruthy();
    expect(screen.getByText("공장·창고 · 땅 90㎡ · 전용 330.5㎡ · 4층 · 2090년")).toBeTruthy();
    expect(screen.queryByText(/위치 추정/)).toBeNull();
  });

  it("calls a deposit with a rent of 0 전세", () => {
    const rent = { dataset_slug: "real_transaction_officetel_rent", cancelled: false };
    renderFound("trades", PNU, {
      realTransaction: {
        transactions: [
          { ...rent, deal_date: "2098-02-01", deposit_10k_krw: 6500, monthly_rent_10k_krw: 0 },
          { ...rent, deal_date: "2098-01-05", deposit_10k_krw: 500, monthly_rent_10k_krw: 45 },
        ],
        transactions_omitted: 0,
      },
    });
    expect(screen.getByText("전세 6,500만")).toBeTruthy();
    expect(screen.getByText("보증금 500만 · 월세 45만")).toBeTruthy();
  });

  const masked = {
    dataset_slug: "real_transaction_industrial_trade",
    deal_date: "2098-02-01",
    deal_amount_10k_krw: 52300,
    jibun_raw: "3**",
    cancelled: false,
  };
  const trades = (transactions: Record<string, unknown>[], transactions_omitted = 0) =>
    renderFound("trades", PNU, { realTransaction: { transactions, transactions_omitted } });

  it("says a masked lot settled on the parcel is placed by inference, and names its bundle's parcels", () => {
    trades([
      {
        ...masked,
        place_identity_grade: "inferred_score",
        place_tier: "linked",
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
  ])("%s", (_what, kind, place_tier, says) => {
    trades([
      {
        ...masked,
        dataset_slug: `real_transaction_${kind}_trade`,
        place_identity_grade: "inferred_score",
        place_tier,
      },
    ]);
    expect(screen.getByText(says)).toBeVisible();
    expect(screen.queryAllByText(/^정확도는/)).toHaveLength(says.includes("%") ? 1 : 0);
  });

  it("counts a masked lot that could be no other parcel, and says nothing measured how often a 토지 deal is right", () => {
    trades([
      {
        ...masked,
        dataset_slug: "real_transaction_land_trade",
        place_identity_grade: "inferred_score",
        place_tier: "sole",
      },
    ]);
    expect(screen.getByText("이 땅의 거래 1건 (위치 추정 1건)")).toBeVisible();
    expect(screen.getByText("위치 추정")).toBeVisible();
    expect(screen.getByText("토지 거래는 얼마나 맞는지 아직 재지 못했어요.")).toBeVisible();
    expect(screen.queryByText(/이 땅일 수도 있는/)).toBeNull();
  });

  it("does not call a masked lot that may be another parcel's this parcel's", () => {
    trades([
      { ...masked, place_identity_grade: "inferred_same_main_lot_group" },
      {
        ...masked,
        dataset_slug: "real_transaction_land_trade",
        place_identity_grade: "inferred_score",
        place_tier: "candidate",
        place_candidate_count: 7,
      },
      {
        ...masked,
        place_identity_grade: "inferred_score",
        place_tier: "candidate",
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
      place_identity_grade: "inferred_score",
      place_tier: "candidate",
      place_candidate_count: 3,
    };
    trades([{ ...masked, place_identity_grade: "code_exact" }, candidate], 2100);
    expect(screen.getByText("이 땅의 거래 1건 이상")).toBeVisible();
    expect(screen.getByText("오래된 거래 2100건은 싣지 않았어요")).toBeVisible();
  });
});
