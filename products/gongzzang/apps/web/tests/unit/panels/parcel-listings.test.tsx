import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { afterEach, expect, it, vi } from "vitest";
import { ParcelListingsCard } from "@/components/panels/parcel/listings";
import koMessages from "@/lib/i18n/ko.json";
import listingsMessages from "@/lib/i18n/messages/listings.ko.json";
import type { Listing } from "@/lib/listings/platform";

vi.mock("@/lib/panel/use-panel-stack", () => ({ usePanelStack: () => ({ push: () => {} }) }));

const PNU = "9999900101100120003";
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

const listing = (n: number, assets: object[]) =>
  ({
    listing_id: `00000000-0000-7000-8000-00000000000${n}`,
    category: "factory",
    asset_type: "building",
    deal_type: "sale",
    sale_price_krw: 480_000_000,
    primary_pnu: PNU,
    assets: assets.map((asset, order_number) => ({
      is_primary: order_number === 0,
      order_number,
      pnu: PNU,
      ...asset,
    })),
  }) as unknown as Listing;

afterEach(() => vi.unstubAllGlobals());

it("lists a building's listings by unit, in its order, and the others as cards", async () => {
  vi.stubGlobal("fetch", async () =>
    Response.json({
      schema_version: "foundation-platform.building_by_pnu_profile.v4",
      pnu: PNU,
      source: { table: "gold.building_panel", iceberg_snapshot_id: "1" },
      buildings: [],
      unlinked_units: [
        ...[203, 204, 205].map((ho) => unit(ho, 2)),
        ...[301, 302].map((ho) => unit(ho, 3)),
        unit(711, 7),
      ],
    }),
  );
  const listings = [
    listing(1, [{ asset_type: "unit", unit_id: unitId(711) }]),
    { ...listing(2, [{ asset_type: "building" }]), scope: "building_only" } as Listing,
    listing(
      3,
      [203, 204].map((ho) => ({ asset_type: "unit", unit_id: unitId(ho) })),
    ),
    listing(
      5,
      [301, 302].map((ho) => ({ asset_type: "unit", unit_id: unitId(ho) })),
    ),
    listing(4, [
      {
        asset_type: "building",
        part: { floors: [{ floor_kind: "basement", floor_number: 1 }], area_m2: 33 },
      },
    ]),
  ];
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <NextIntlClientProvider locale="ko" messages={{ ...koMessages, ...listingsMessages }}>
        <ParcelListingsCard
          entry={{ kind: "parcel", id: PNU, view: "listings" } as never}
          data={{ listings, number_matched: 4 } as never}
        />
      </NextIntlClientProvider>
    </QueryClientProvider>,
  );
  await screen.findByText("711호");
  const rows = within(screen.getByRole("list", { name: "호별 매물" })).getAllByRole("button");
  expect(rows.map((row) => row.textContent)).toEqual([
    "203호 외 1개매매 4억 8,000만원",
    "3층 전부(2호)매매 4억 8,000만원합계 168㎡ (50.8평)",
    "711호매매 4억 8,000만원7층 · 84㎡ (25.4평)",
    "건물 일부매매 4억 8,000만원지하 1층 · 33㎡ (10.0평)",
  ]);
  const card = screen.getByTestId("listing-card");
  expect(within(card).getByText("건물만 · 땅 제외")).toBeDefined();
});
