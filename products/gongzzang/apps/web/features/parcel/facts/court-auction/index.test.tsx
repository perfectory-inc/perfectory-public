import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { opened, PNU, parcel, renderParcel, unfold } from "@/tests/parcel-panel";
import { press } from "@/tests/show";

// Synthetic only (public-repo fixture-safety): made-up items, no real court data or place names.
const round = (extra: object) => ({
  court_office_code: "B999999",
  case_no: "20990130000001",
  property_seq: 1,
  item_seq: 1,
  user_case_no: "2099타경1",
  sale_date: "2099-04-15",
  minimum_bid_price_krw: 70_000_000,
  appraisal_amount_krw: 100_000_000,
  failed_bid_count: 1,
  ...extra,
});

describe("a parcel's court auctions", () => {
  it("counts an item's 목록 once, says its least price, and opens it", () => {
    renderParcel(parcel(), {
      courtAuction: {
        rounds: [round({}), round({ item_seq: 2 }), round({ property_seq: 2 })],
        receivedOn: "2099-01-05",
      },
    });
    expect(screen.getByText("경매 · 공매 2건")).toBeVisible();
    expect(screen.getAllByText("최저 7,000만")).toHaveLength(2);
    expect(screen.getAllByText("감정가의 70% · 유찰 1회 · 매각기일 2099.04.15")).toHaveLength(2);
    expect(
      screen.getByText("1월 5일에 받은 법원 자료예요. 입찰 전에 법원경매정보에서 꼭 확인하세요."),
    ).toBeVisible();
    screen.getAllByRole("button", { name: /^경매, 최저 7,000만/ })[1]?.click();
    expect(opened).toEqual([
      { kind: "sale", id: expect.stringMatching(`^${PNU}-court-.+-2$`), view: "summary" },
    ]);
  });

  it("keeps an item whose day passed and says its result has not come", () => {
    renderParcel(parcel(), { courtAuction: { rounds: [round({ sale_date: "2020-01-02" })] } });
    expect(screen.getByText("결과를 아직 받지 못했어요")).toBeVisible();
    expect(
      screen.getByText("받은 날을 알 수 없는 자료예요. 입찰 전에 꼭 확인하세요."),
    ).toBeVisible();
  });

  it("says the 경매 it could not read instead of having none", async () => {
    renderParcel(
      parcel(),
      { courtAuction: undefined },
      async (url) => new Response(null, { status: url.includes("/v1/deals") ? 404 : 503 }),
    );
    expect(await screen.findByText("불러오지 못한 것이 있어요")).toBeVisible();
    expect(screen.getByText("경매")).toBeVisible();
    press("다시 불러오기");
  });

  it("folds the parcel's 매각결과, each with what it sold for", () => {
    renderParcel(parcel(), {
      courtAuction: {
        rounds: [],
        sale_results: [
          {
            case_no: "9999타경00009",
            user_case_no: "2099타경9",
            building_name: "테스트 결과 물건",
            appraisal_amount_krw: 100000000,
            minimum_bid_price_krw: 0,
            sale_amount_krw: 81000000,
            sale_date: "2099-01-01",
            failed_bid_count: 0,
          },
        ],
        sale_result_total: 3,
      },
    });
    unfold("지난 경매 결과");
    expect(screen.getByText("8,100만에 팔림")).toBeVisible();
    expect(screen.getByText("2099타경9 · 테스트 결과 물건 · 감정가 1억")).toBeVisible();
  });
});
