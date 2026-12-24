import { fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { anchors, PNU, parcel, renderParcel } from "@/tests/parcel-panel";

describe("parcel panel header", () => {
  it("names the legal dong from the document and spells the lot from the PNU", () => {
    renderParcel(parcel({ legal_dong: { name: "가가시 나나구 다다동", lowest_name: "다다동" } }));
    expect(screen.getByText("가가시 나나구 다다동")).toBeTruthy();
    expect(screen.getByRole("heading", { level: 2 }).textContent).toBe("다다동 12-3");
  });

  it("leaves out the dong the document does not name, and never shows its code", () => {
    renderParcel(parcel());
    const heading = screen.getByRole("heading", { level: 2 });
    expect(heading.textContent).toBe("12-3");
    expect(heading.parentElement?.textContent).toBe("12-3");
  });
});

describe("parcel panel categories", () => {
  it("shows no category bar while 필지정보 is the only category", async () => {
    renderParcel(parcel());
    await waitFor(() => expect(screen.getByText("12-3")).toBeTruthy());
    expect(screen.queryByRole("navigation", { name: "필지 정보 갈래" })).toBeNull();
  });

  it("adds 실거래 with its count, and labels a deal linked by inference 추정", async () => {
    const deal = {
      dataset_slug: "real_transaction_industrial_trade",
      deal_date: "2098-02-01",
      deal_amount_10k_krw: 52300,
      cancelled: false,
      place_identity_grade: "code_exact",
      building_area_m2: 84.97,
      building_area_kind: "exclusive",
    };
    renderParcel(parcel(), {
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
    const bar = await screen.findByRole("navigation", { name: "필지 정보 갈래" });
    const realTransaction = within(bar).getByRole("button", { name: "실거래 1" });
    fireEvent.click(realTransaction);
    expect(await screen.findByText("5억 2,300만원")).toBeTruthy();
    expect(anchors()).toEqual(["이 필지의 실거래", "같은 동 참고 거래"]);
    expect(screen.getByText("지번 4**")).toBeTruthy();
    expect(screen.getByText("추정")).toBeTruthy();
    // A category not held whole says from when, in its own words; no source line.
    expect(screen.getByText("상업/업무용 매매 2095-05 이후")).toBeTruthy();
    expect(screen.getByText("아파트 전월세 아직 없음")).toBeTruthy();
    expect(screen.queryByText(/실거래가 공개시스템/)).toBeNull();
  });

  it("labels a scored deal by its tier and measured accuracy, and names a bundle's parcels", async () => {
    const masked = {
      dataset_slug: "real_transaction_industrial_trade",
      deal_amount_10k_krw: 52300,
      jibun_raw: "3**",
      cancelled: false,
      place_identity_grade: "inferred_score",
    };
    renderParcel(parcel(), {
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
    const bar = await screen.findByRole("navigation", { name: "필지 정보 갈래" });
    fireEvent.click(within(bar).getByRole("button", { name: "실거래 3" }));
    expect(await screen.findByText("추정 · 정확도 99%")).toBeTruthy();
    expect(screen.getByText("함께 거래된 필지 300-1, 300-2")).toBeTruthy();
    expect(screen.getByText("후보 · 정확도 45%")).toBeTruthy();
    expect(screen.getByText("후보 · 정확도 미측정")).toBeTruthy();
    expect(screen.getByText(/후보 거래는 지번이 가려져/)).toBeTruthy();
  });
});
