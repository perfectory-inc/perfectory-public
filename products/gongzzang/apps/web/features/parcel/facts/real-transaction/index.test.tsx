import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { PNU, renderFound } from "@/tests/parcel-panel";

describe("a parcel's deals", () => {
  it("counts the parcel's own, and labels a deal linked by inference 추정", () => {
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
        as_of_month: "2098-05-01",
        transactions: [deal],
        transactions_omitted: 0,
        comparables: [
          {
            deal_date: "2098-03-02",
            deal_amount_10k_krw: 8000,
            jibun_raw: "4**",
            building_area_m2: 120.5,
            pnu: PNU,
            place_identity_grade: "inferred_attributes",
          },
        ],
        comparables_from: "2095-05-01",
        region: { datasets: [] },
        coverage: [
          { dataset_slug: "real_transaction_commercial_trade", from_month: "2095-05" },
          { dataset_slug: "real_transaction_apartment_rent", from_month: null },
        ],
        transactionTotal: 1,
      },
    });
    expect(screen.getByText("이 땅의 거래 1건")).toBeTruthy();
    expect(screen.getByText("5억 2,300만원")).toBeTruthy();
    expect(screen.getByText("같은 동의 공장·창고")).toBeTruthy();
    expect(screen.getByText(/지번 4\*\*/)).toBeTruthy();
    expect(screen.getByText("추정")).toBeTruthy();
    // A category not held whole says from when, in its own words; no source line.
    expect(screen.getByText("상업/업무용 매매 2095.05 이후")).toBeTruthy();
    expect(screen.getByText("아파트 전월세 아직 없음")).toBeTruthy();
    expect(screen.queryByText(/실거래가 공개시스템/)).toBeNull();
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
        comparables: [],
        region: { datasets: [] },
        transactionTotal: 2,
      },
    });
    expect(screen.getByText("전세 6,500만원")).toBeTruthy();
    expect(screen.getByText("보증금 500만원 · 월세 45만원")).toBeTruthy();
  });

  it("labels a scored deal by its tier and measured accuracy, and names a bundle's parcels", () => {
    const masked = {
      dataset_slug: "real_transaction_industrial_trade",
      deal_amount_10k_krw: 52300,
      jibun_raw: "3**",
      cancelled: false,
      place_identity_grade: "inferred_score",
    };
    renderFound("trades", PNU, {
      realTransaction: {
        as_of_month: "2098-05-01",
        transactions: [
          {
            ...masked,
            deal_date: "2098-02-01",
            place_tier: "linked",
            place_accuracy: 0.9957,
            place_lots: ["9999900000103000001", "9999900000103000002"],
          },
          { ...masked, deal_date: "2098-01-05", place_tier: "candidate", place_accuracy: 0.4571 },
          {
            ...masked,
            deal_date: "2098-01-02",
            place_tier: "candidate",
            place_accuracy: null,
            place_accuracy_state: "unmeasured",
          },
        ],
        transactions_omitted: 0,
        comparables: [],
        comparables_from: "2095-05-01",
        region: { datasets: [] },
        transactionTotal: 3,
      },
    });
    expect(screen.getByText("추정 · 정확도 99%")).toBeTruthy();
    expect(screen.getByText("함께 거래된 필지 300-1, 300-2")).toBeTruthy();
    expect(screen.getByText("후보 · 정확도 45%")).toBeTruthy();
    expect(screen.getByText("후보 · 정확도 미측정")).toBeTruthy();
    expect(screen.getByText(/후보는 지번이 가려져/)).toBeTruthy();
  });
});
