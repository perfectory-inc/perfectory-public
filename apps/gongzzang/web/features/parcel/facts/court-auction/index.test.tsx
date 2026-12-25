import { fireEvent, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { categories, parcel, renderParcel } from "@/tests/parcel-panel";

describe("a parcel's court auctions", () => {
  it("adds 경매 with its count when the parcel has court auctions", async () => {
    // Synthetic only (public-repo fixture-safety): made-up items, no real court data or place names.
    renderParcel(parcel(), {
      courtAuction: {
        rounds: [{ building_name: "테스트 물건" }, { building_name: "테스트 물건" }],
        source_attribution: "대한민국법원 법원경매정보",
      },
    });
    await screen.findByRole("navigation", { name: "필지 정보 갈래" });
    expect(categories()).toEqual(["필지정보", "경매 2"]);
  });

  it("says the 경매 it could not read instead of having none", async () => {
    renderParcel(
      parcel(),
      { courtAuction: undefined },
      async () => new Response(null, { status: 503 }),
    );
    expect((await screen.findByRole("alert")).textContent).toContain(
      "불러오지 못한 정보가 있어요: 경매",
    );
  });

  it("counts a parcel's 매각결과 in 경매 and lists them with their 매각가", async () => {
    // Synthetic only (public-repo fixture-safety): a made-up result, no real court data or place names.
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
        source_attribution: "대한민국법원 법원경매정보",
      },
    });
    const bar = await screen.findByRole("navigation", { name: "필지 정보 갈래" });
    const tab = within(bar)
      .getAllByRole("button")
      .find((b) => b.textContent === "경매 3");
    expect(tab).toBeDefined();
    fireEvent.click(tab as HTMLElement);
    expect(await screen.findByText("매각결과 (3)")).toBeInTheDocument();
    expect(screen.getByText("테스트 결과 물건")).toBeInTheDocument();
    expect(screen.getByText("매각가")).toBeInTheDocument();
    expect(screen.queryByText("최저매각가")).toBeNull();
    expect(screen.queryByText("유찰")).toBeNull();
    expect(screen.queryByText("대한민국법원 법원경매정보")).toBeNull();
  });
});
