import { screen } from "@testing-library/react";
import { expect, it } from "vitest";
import { opened, renderParcel } from "@/tests/parcel-panel";
import { PLACE, parcel } from "@/tests/parcels";

it("lists what Onbid sells on the parcel, one row for all rounds of an item", () => {
  const round = (bid_ends_at: string, extra: object = {}) => ({
    bid_ends_at,
    item_name: "테스트 물건",
    lowest_bid_price_krw: 50_000_000,
    appraisal_amount_krw: 100_000_000,
    ...extra,
  });
  // One item announced twice, and another.
  const first = round("2098-12-30T08:00:00Z", { bid_begins_at: "2098-12-28T01:00:00Z" });
  const items = [
    { cltr_mng_no: "X-0001", rounds: [first] },
    { cltr_mng_no: "X-0001", rounds: [round("2099-01-06T08:00:00Z")] },
    { cltr_mng_no: "X-0002", rounds: [round("2099-01-01T08:00:00Z")] },
  ];
  renderParcel(
    parcel({ public_auction: { announcements: items.map((item) => ({ items: [item] })) } }),
  );
  expect(screen.getByText("경매 · 공매 2건")).toBeVisible();
  expect(screen.getByText("공매 · X-0001")).toBeVisible();
  // Before bidding begins the day it begins, after that the day it ends.
  expect(screen.getByText(/입찰 시작 2098\.12\.28/)).toBeVisible();
  expect(screen.getByText(/입찰 마감 2099\.01\.01/)).toBeVisible();
  screen.getAllByRole("button", { name: /^공매, 최저 5,000만/ })[0]?.click();
  expect(opened).toEqual([{ kind: "sale", id: `${PLACE}-onbid-X-0001`, view: "summary" }]);
});
