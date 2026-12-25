import { screen, within } from "@testing-library/react";
import { expect, it } from "vitest";
import { opened, PNU, parcel, renderParcel } from "@/tests/parcel-panel";

const unitId = (ho: number) => `00000000-0000-8000-8000-000000000${ho}`;
const unit = (ho: number, floor_number: number) => ({
  id: unitId(ho),
  parcel_id: "00000000-0000-8000-8000-000000000009",
  building_id: null,
  building_name: "가상센터",
  dong_name: "",
  ho_name: String(ho),
  ho_number: ho,
  floor_kind: "above_ground",
  floor_number,
  exclusive_area_m2: 84,
  usage_name: "공장",
  structure_name: "",
});
const listing = (n: number, spaces: object[]) => ({
  listing_id: `00000000-0000-7000-8000-00000000000${n}`,
  category: "factory",
  deal_type: "sale",
  sale_price_krw: 480_000_000,
  parcels: [{ pnu: PNU }],
  spaces: spaces.map((space) => ({ pnu: PNU, ...space })),
});
const units = (...hos: number[]) => hos.map((ho) => ({ unit_id: unitId(ho) }));

it("says there is none, not nothing", () => {
  renderParcel(parcel());
  expect(screen.getByText("이 땅의 매물")).toBeVisible();
  expect(screen.getByText("지금은 나온 매물이 없어요.")).toBeVisible();
});

it("lists a building's listings by unit, in its order, and opens the one pressed", async () => {
  renderParcel(parcel(), {
    listings: {
      items: [
        { listing: listing(1, units(711)) },
        { listing: listing(3, units(203, 204)) },
        { listing: listing(5, units(301, 302)) },
        {
          listing: listing(4, [
            {
              floors: [{ floor_kind: "basement", floor_number: 1 }],
              area_m2: 33,
            },
          ]),
        },
      ],
      next_page_token: null,
    },
    buildings: {
      buildings: [],
      unlinked_units: [
        ...[203, 204, 205].map((ho) => unit(ho, 2)),
        ...[301, 302].map((ho) => unit(ho, 3)),
        unit(711, 7),
      ],
    },
  });
  const heading = await screen.findByText("이 땅의 매물 4개");
  await screen.findByText(/711호/);
  const section = heading.closest("section") as HTMLElement;
  const rows = within(section).getAllByRole("button");
  expect(rows.map((row) => row.getAttribute("aria-label"))).toEqual([
    "매매 4억 8,000만원, 공장, 203호 외 1개",
    "매매 4억 8,000만원, 공장, 3층 전부(2호), 합계 168㎡ (50.8평)",
    "매매 4억 8,000만원, 공장, 711호, 7층, 84㎡ (25.4평)",
    "매매 4억 8,000만원, 공장, 건물 일부, 지하 1층, 33㎡ (10.0평)",
  ]);
  rows[2]?.click();
  expect(opened.at(-1)).toEqual({
    kind: "listing",
    id: listing(1, []).listing_id,
    view: "summary",
  });
});
