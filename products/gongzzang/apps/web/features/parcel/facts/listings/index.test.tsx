import { screen, within } from "@testing-library/react";
import { expect, it } from "vitest";
import type { ListingCard } from "@/lib/listings/platform";
import { opened, parcel, renderParcel } from "@/tests/parcel-panel";

type Offered = NonNullable<ListingCard["offered"]>;
const idOf = (n: number) => `00000000-0000-7000-8000-00000000000${n}`;
const view = (
  n: number,
  offered: Offered | null,
  floor: string | null,
  floor_m2: number | null,
) => ({
  listing: {
    listing_id: idOf(n),
    category: "factory",
    deal_type: "sale",
    sale_price_krw: 480_000_000,
  },
  offered,
  building: { built_year: null, name: null, floor },
  area: { land_m2: null, floor_m2, main: "floor" },
  photo: null,
});
const unit = (name: string, count = 1): Offered => ({ kind: "unit", name, count });

it("says there is none, not nothing", () => {
  renderParcel(parcel());
  expect(screen.getByText("이 땅의 매물")).toBeVisible();
  expect(screen.getByText("지금은 나온 매물이 없어요.")).toBeVisible();
});

it("lists a building's listings whole first, then by unit, and opens the one pressed", async () => {
  renderParcel(parcel(), {
    listings: {
      items: [
        view(1, unit("711"), "7층", 84),
        view(2, unit("1002"), null, null),
        view(3, unit("가동 203", 2), "2층", 168),
        view(4, { kind: "part", name: null, count: 1 }, "지하 1층", 33),
        view(5, { kind: "building", name: null, count: 1 }, null, 330),
      ],
      next_page_token: null,
    },
  });
  const heading = await screen.findByText("이 땅의 매물 5개");
  const section = heading.closest("section") as HTMLElement;
  const rows = within(section).getAllByRole("button");
  expect(rows.map((row) => row.getAttribute("aria-label"))).toEqual([
    "매매 4억 8,000만, 공장",
    "매매 4억 8,000만, 공장, 711호, 7층, 84㎡ (25.4평)",
    "매매 4억 8,000만, 공장, 1002호",
    "매매 4억 8,000만, 공장, 가동 203호 외 1곳",
    "매매 4억 8,000만, 공장, 건물 일부, 지하 1층, 33㎡ (10.0평)",
  ]);
  rows[1]?.click();
  expect(opened.at(-1)).toEqual({
    kind: "listing",
    id: idOf(1),
    view: "summary",
  });
});
