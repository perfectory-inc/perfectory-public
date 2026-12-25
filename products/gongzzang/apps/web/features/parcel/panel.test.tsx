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

  it("shows the parcel's own deals, or its neighbours' when it has none, and opens them all", () => {
    const near = (jibun: string) => ({
      deal_date: "2098-03-02",
      deal_amount_10k_krw: 8000,
      jibun_raw: jibun,
    });
    renderParcel(parcel(), {
      realTransaction: {
        transactions: [],
        transactionTotal: 0,
        comparables: ["1**", "2**", "3**", "4**"].map(near),
      },
    });
    expect(screen.getByText("같은 동의 공장·창고")).toBeVisible();
    expect(screen.getByText(/3\*\*/)).toBeVisible();
    expect(screen.queryByText(/4\*\*/)).toBeNull();
    press("실거래 4건 모두 보기");
    expect(opened).toEqual([{ kind: "parcel", id: PNU, view: "trades" }]);
  });
});
