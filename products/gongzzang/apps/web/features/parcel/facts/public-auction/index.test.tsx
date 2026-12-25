import { screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { opened, PNU, parcel, renderParcel } from "@/tests/parcel-panel";

it("lists what Onbid sells on the parcel, one row for all rounds of an item", () => {
  const round = (cltr_mng_no: string, extra: object) => ({
    cltr_mng_no,
    item_name: "테스트 물건",
    lowest_bid_price_krw: 50_000_000,
    appraisal_amount_krw: 100_000_000,
    ...extra,
  });
  renderParcel(parcel(), {
    publicAuction: {
      rounds: [
        round("X-0001", {
          bid_begins_at: "2098-12-28T01:00:00.000Z",
          bid_ends_at: "2098-12-30T08:00:00.000Z",
        }),
        round("X-0001", { bid_ends_at: "2099-01-06T08:00:00.000Z" }),
        round("X-0002", { bid_ends_at: "2099-01-01T08:00:00.000Z" }),
      ],
    },
  });
  expect(screen.getByText("경매 · 공매 2건")).toBeVisible();
  expect(screen.getByText("공매 · X-0001")).toBeVisible();
  // Before bidding begins the day it begins, after that the day it ends.
  expect(screen.getByText(/입찰 시작 2098\.12\.28/)).toBeVisible();
  expect(screen.getByText(/입찰 마감 2099\.01\.01/)).toBeVisible();
  screen.getAllByRole("button", { name: /^공매, 최저 5,000만원/ })[0]?.click();
  expect(opened).toEqual([{ kind: "sale", id: `${PNU}-onbid-X-0001`, view: "summary" }]);
});
