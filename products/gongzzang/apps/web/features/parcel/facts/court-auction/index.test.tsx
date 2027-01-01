import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { opened, renderParcel, unfold } from "@/tests/parcel-panel";
import { editionOf, PLACE, parcel } from "@/tests/parcels";

// Synthetic only (public-repo fixture-safety): made-up items, no real court data or place names.
const round = (extra: object = {}) => ({
  item_seq: 1,
  sale_date: "2099-04-15",
  minimum_bid_price_krw: 70_000_000,
  appraisal_amount_krw: 100_000_000,
  failed_bid_count: 1,
  ...extra,
});
const auction = (...items: ReturnType<typeof round>[][]) =>
  parcel({
    court_auction: {
      cases: [
        {
          court_office_code: "B999999",
          case_no: "20990130000001",
          user_case_no: "2099타경1",
          items: items.map((rounds, at) => ({ property_seq: at + 1, rounds })),
        },
      ],
      sale_result_total: 0,
    },
  });

describe("a parcel's court auctions", () => {
  it("counts an item's 목록 once, says its least price, and opens it", () => {
    renderParcel(auction([round(), round({ item_seq: 2 })], [round()]), {
      edition: editionOf({ court_auction: "2099-01-05" }),
    });
    expect(screen.getByText("경매 · 공매 2건")).toBeVisible();
    expect(screen.getAllByText("최저 7,000만")).toHaveLength(2);
    expect(screen.getAllByText("감정가의 70% · 유찰 1회 · 매각기일 2099.04.15")).toHaveLength(2);
    expect(
      screen.getByText("1월 5일에 받은 법원 자료예요. 입찰 전에 법원경매정보에서 꼭 확인하세요."),
    ).toBeVisible();
    screen.getAllByRole("button", { name: /^경매, 최저 7,000만/ })[1]?.click();
    expect(opened).toEqual([
      { kind: "sale", id: `${PLACE}-court-20990130000001-2`, view: "summary" },
    ]);
  });

  it("keeps an item whose day passed and says its result has not come", () => {
    renderParcel(auction([round({ sale_date: "2020-01-02" })]));
    expect(screen.getByText("결과를 아직 받지 못했어요")).toBeVisible();
    expect(
      screen.getByText("받은 날을 알 수 없는 자료예요. 입찰 전에 꼭 확인하세요."),
    ).toBeVisible();
  });

  it("names the 경매 that is withheld instead of having none", () => {
    renderParcel(parcel({ court_auction: "withheld" }));
    expect(screen.getByText("지금 볼 수 없는 자료: 경매")).toBeVisible();
    expect(screen.queryByText(/경매 · 공매/)).toBeNull();
  });

  it("folds the parcel's 매각결과, each with what it sold for", () => {
    renderParcel(
      parcel({
        court_auction: {
          cases: [],
          sale_results: [
            {
              case_no: "20990130000009",
              court_office_code: "B999999",
              property_seq: 1,
              user_case_no: "2099타경9",
              building_name: "테스트 결과 물건",
              appraisal_amount_krw: 100_000_000,
              minimum_bid_price_krw: 0,
              sale_amount_krw: 81_000_000,
              sale_date: "2099-01-01",
              failed_bid_count: 0,
            },
          ],
          sale_result_total: 3,
        },
      }),
    );
    unfold("지난 경매 결과");
    expect(screen.getByText("8,100만에 팔림")).toBeVisible();
    expect(screen.getByText("2099타경9 · 테스트 결과 물건 · 감정가 1억")).toBeVisible();
  });
});
