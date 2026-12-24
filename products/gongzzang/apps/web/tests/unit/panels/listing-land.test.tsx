import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { cleanup, render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { afterEach, expect, it, vi } from "vitest";
import { ListingSummaryCard } from "@/components/panels/listing/summary";
import koMessages from "@/lib/i18n/ko.json";
import listingsMessages from "@/lib/i18n/messages/listings.ko.json";
import type { Listing } from "@/lib/listings/platform";

vi.mock("@/lib/panel/use-panel-stack", () => ({ usePanelStack: () => ({ push: () => {} }) }));
vi.mock("@/components/bookmarks/bookmark-button", () => ({ BookmarkButton: () => null }));
vi.mock("@/components/listings/report-listing", () => ({ ReportListingButton: () => null }));

const PNU = "9999900101100120003";
const LOT = "9999900101100130000";
const lot = (pnu: string, area_m2: number | null, state = "live") => ({
  pnu,
  place_id: `p_${pnu.slice(11, 15)}`,
  role: "attached",
  state,
  area_m2,
});
const whole = { lots: [lot(PNU, 330.5), lot(LOT, 1000)], land_area_m2: 1330.5 };

/** The detail's land, by its name, of a listing of the building on both parcels with `changes`. */
async function landOfListing(changes: object, site: object = whole) {
  const asked: string[] = [];
  vi.stubGlobal("fetch", async (input: RequestInfo | URL) => {
    const url = String(input instanceof Request ? input.url : input);
    asked.push(url);
    if (url.includes("/v1/places:lookup")) return Response.json({ place_id: "p_0012" });
    if (url.includes("/building-sites")) {
      return Response.json({ pnu: PNU, place_id: "p_0012", area_m2: 330.5, sites: [site] });
    }
    if (!url.includes("/v1/parcels/by-pnu/")) return new Response(null, { status: 404 });
    const pnu = url.includes(LOT) ? LOT : PNU;
    return Response.json({
      schema_version: "1",
      pnu,
      characteristics: { area_m2: pnu === LOT ? 1000 : 330.5 },
    });
  });
  const listing = {
    listing_id: "00000000-0000-7000-8000-000000000001",
    category: "factory",
    asset_type: "building",
    deal_type: "sale",
    sale_price_krw: 1,
    visibility: "public",
    primary_pnu: PNU,
    updated_at: "2026-12-24T00:00:00Z",
    description: { type: "doc", content: [] },
    scope: "all",
    assets: [{ asset_type: "building", is_primary: true, order_number: 0, pnu: PNU }],
    ...changes,
  } as unknown as Listing;
  render(
    <QueryClientProvider
      client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
    >
      <NextIntlClientProvider locale="ko" messages={{ ...koMessages, ...listingsMessages }}>
        <ListingSummaryCard entry={{ kind: "listing" } as never} data={listing} />
      </NextIntlClientProvider>
    </QueryClientProvider>,
  );
  const name = await screen.findByText(/^(토지 면적|건물이 선 땅)$/);
  const said = [name.textContent, name.nextElementSibling?.textContent];
  const offered = screen.queryByText("내놓는 것")?.nextElementSibling?.textContent;
  const out = screen.queryByText("빠지는 땅")?.nextElementSibling?.textContent;
  cleanup();
  return { said, offered, out, asked: asked.some((url) => url.includes("/building-sites")) };
}

afterEach(() => vi.unstubAllGlobals());

it("says the land its building stands on, each parcel once, and what of it is not offered", async () => {
  const together = "1,330.5㎡ · 402.5평 (2필지 합계)";
  expect((await landOfListing({})).said).toEqual(["토지 면적", together]);
  // The other parcel named too is not counted twice.
  const named = { asset_type: "land", is_primary: false, order_number: 1, pnu: LOT };
  const building = { asset_type: "building", is_primary: true, order_number: 0, pnu: PNU };
  expect((await landOfListing({ assets: [building, named] })).said[1]).toBe(together);
  // Where the land is not offered its area does not read as what is.
  for (const scope of ["building_only", "part"]) {
    expect((await landOfListing({ scope })).said).toEqual(["건물이 선 땅", together]);
  }
  const { said, out } = await landOfListing({ excluded_place_ids: ["p_0013"] });
  expect(said[1]).toBe("330.5㎡ · 100.0평");
  // Which land it is, not only how many.
  expect(out).toContain("13");
  expect(out).toContain("1,000㎡ · 302.5평");
});

it("says the land goes too when an unanswered listing lists it under every building", async () => {
  const at = (asset_type: string, pnu: string) => ({ asset_type, pnu });
  const offered = async (...assets: object[]) =>
    (await landOfListing({ scope: undefined, assets })).offered;
  const unsaid = "땅 포함 여부 확인 필요";
  expect(await offered(at("land", PNU), at("building", PNU))).toBe("땅 포함");
  expect(await offered(at("building", PNU))).toBe(unsaid);
  expect(await offered(at("land", PNU), at("building", PNU), at("building", LOT))).toBe(unsaid);
});

it("says the named parcel alone when another is not known, and asks nothing more of land", async () => {
  const unknown = {
    lots: [lot(PNU, 330.5), lot(LOT, null, "unknown")],
    land_area_m2: null,
    land_area_unknown_reason: "lot_unknown",
  };
  expect((await landOfListing({}, unknown)).said[1]).toBe(
    "적힌 주소만 330.5㎡ · 100.0평 · 외 1필지",
  );
  const land = { asset_type: "land", is_primary: true, order_number: 0, pnu: PNU };
  expect(await landOfListing({ category: "land", assets: [land] })).toEqual({
    said: ["토지 면적", "330.5㎡ · 100.0평"],
    asked: false,
  });
});
