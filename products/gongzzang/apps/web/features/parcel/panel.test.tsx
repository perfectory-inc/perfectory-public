import { screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { folded, folds, opened, PNU, parcel, renderParcel } from "@/tests/parcel-panel";
import { press } from "@/tests/show";

/** The panel names itself; the parcel's own name is the heading under it. */
const name = () => screen.getAllByRole("heading", { level: 2 })[1];

describe("the parcel panel", () => {
  it("names the legal dong from the document and spells the lot from the PNU", () => {
    renderParcel(parcel({ legal_dong: { name: "가가시 나나구 다다동", lowest_name: "다다동" } }));
    expect(screen.getByRole("region", { name: "필지" })).toBeVisible();
    expect(name()).toHaveTextContent(/^다다동 12-3$/);
    // The region above is not said twice.
    expect(screen.getByText("가가시 나나구")).toBeVisible();
  });

  it("leaves out the dong the document does not name, and never shows its code", () => {
    renderParcel(parcel());
    expect(name()).toHaveTextContent(/^12-3$/);
    expect(name()?.parentElement).toHaveTextContent(/^12-3$/);
  });

  it("folds the public record, only what there is of it", () => {
    renderParcel(parcel());
    expect(folded()).toEqual(["땅"]);
    expect(folds()[0]?.[1]).toBe("펼쳐서 보기");
  });

  it("says what it could not read by name, and reads that again when asked", async () => {
    let broken = true;
    renderParcel(parcel(), { courtAuction: undefined, factories: undefined }, async () =>
      broken ? new Response(null, { status: 503 }) : new Response(null, { status: 404 }),
    );
    expect(await screen.findByText("경매 · 등록공장")).toBeVisible();
    broken = false;
    press("다시 불러오기");
    await expect.poll(() => screen.queryByText("불러오지 못한 것이 있어요")).toBeNull();
  });

  const TOWN = {
    regions: [{ legal_dong_code: PNU.slice(0, 10), name: "가람시 새벽면" }],
    regions_partial: false,
    years: [{ year: 2097, deal_count: 1, land_deal_count: 1, land_price_per_m2_10k_krw: 50 }],
    recent: [
      { deal_date: "2097-03-02", deal_amount_10k_krw: 8000, legal_dong_code: PNU.slice(0, 10) },
    ],
  };
  const factory = parcel({ characteristics: { land_category: "공장용지", area_m2: 330.5 } });
  const own = {
    transactions: [
      {
        dataset_slug: "real_transaction_industrial_trade",
        deal_date: "2098-02-01",
        deal_amount_10k_krw: 52300,
      },
    ],
    transactions_omitted: 0,
    transactionTotal: 1,
  };

  it("shows the parcel's own deals and opens them all, with no question of its 법정동", async () => {
    const asked: string[] = [];
    renderParcel(factory, { realTransaction: own }, async (url) => {
      asked.push(url);
      return new Response(null, { status: 404 });
    });
    expect(screen.getByText("이 땅의 거래 1건")).toBeVisible();
    expect(screen.getByText("5억 2,300만")).toBeVisible();
    press("이 땅과 같은 동의 실거래 모두 보기");
    expect(opened).toEqual([{ kind: "parcel", id: PNU, view: "trades" }]);
    expect(asked.filter((url) => url.includes("factory-deals"))).toEqual([]);
  });

  it("shows a factory's or a warehouse's 법정동 when it has no deal of its own", async () => {
    const asked: string[] = [];
    renderParcel(factory, {}, async (url) => {
      asked.push(url);
      return url.includes("/v1/factory-deals")
        ? Response.json(TOWN)
        : new Response(null, { status: 404 });
    });
    expect(await screen.findByText("8,000만")).toBeVisible();
    expect(
      screen.getByText("가람시 새벽면의 공장과 창고 거래예요. 이 땅의 거래가 아니에요."),
    ).toBeVisible();
    expect(asked.filter((url) => url.includes("factory-deals"))).toEqual([
      expect.stringMatching(new RegExp(`/v1/factory-deals\\?legal_dong_code=${PNU.slice(0, 10)}$`)),
    ]);
  });

  it("says nothing of its 법정동 on other land", () => {
    renderParcel(parcel({ characteristics: { land_category: "대" } }));
    expect(screen.queryByText("근처 공장 실거래")).toBeNull();
  });
});
