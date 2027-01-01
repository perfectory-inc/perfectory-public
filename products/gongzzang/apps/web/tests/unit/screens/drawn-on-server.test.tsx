// @vitest-environment node

import { NarrowGuess } from "@perfectory/ui";
import { dehydrate, QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { NextIntlClientProvider } from "next-intl";
import { prerender } from "react-dom/static";
import { beforeEach, expect, it, vi } from "vitest";
import { words } from "@/lib/i18n/words";
import { CAPITAL, listingCountQuery, listingsQuery } from "@/lib/listings/asks";
import { type ListingView, listingPanelKey } from "@/lib/listings/platform";
import type { FirstRead } from "@/lib/panel/first-read";
import type { PanelStackEntry } from "@/lib/panel/types";
import { Find } from "@/screens/find/find";
import { FirstReadProvider, PANELS } from "@/screens/find/opened";

const PNU = "9999900000100120003";
const ID = "00000000-0000-7000-8000-000000000001";
const AT = "7df3859c-1e0a-51fa-8b7d-9a1c2e3f4a5b";
/** One of each kind; every pair of kind and view has its panel (`opened.test.tsx`). */
const NAMES: Record<PanelStackEntry["kind"], string> = {
  parcel: PNU,
  building: `${PNU}-99999-1`,
  sale: `${PNU}-court-1`,
  complex: AT,
  town: "99999000",
  listing: ID,
  report: ID,
  entrust: ID,
};

const VIEW = {
  listing: {
    listing_id: ID,
    category: "factory",
    deal_type: "sale",
    sale_price_krw: 1_234_567_000,
    transaction_method: "direct",
    visibility: "public",
    updated_at: "2026-12-24T00:00:00Z",
    scope: "all",
    parcels: [{ pnu: PNU }],
    spaces: [{ pnu: PNU }],
  },
  address: "가상도 가상시 다다동 12-3",
  area: { land_m2: 1652.4, floor_m2: 330.5, main: "floor" },
  point: null,
  unit_price: null,
  organization_id: null,
  building: { built_year: 2001, name: null, floor: null },
  industries: [],
} as unknown as ListingView;

let search = "";
vi.mock("next/navigation", () => ({
  usePathname: () => "/listings",
  useSearchParams: () => new URLSearchParams(search),
  useRouter: () => ({}),
}));

const errors = vi.fn();
beforeEach(() => {
  errors.mockClear();
  vi.stubGlobal("fetch", () => {
    throw new Error("the server asks for nothing as it draws");
  });
});

/** The find screen as the server draws it for the address, all of it that comes before any code. */
async function drawn(phone: boolean, first: FirstRead | null = null): Promise<string> {
  const { prelude } = await prerender(
    <NextIntlClientProvider locale="ko" timeZone="Asia/Seoul" messages={words}>
      <QueryClientProvider client={new QueryClient()}>
        <FirstReadProvider value={first}>
          <NarrowGuess value={phone}>
            <Find />
          </NarrowGuess>
        </FirstReadProvider>
      </QueryClientProvider>
    </NextIntlClientProvider>,
    { onError: errors },
  );
  return new Response(prelude).text();
}

it.each(Object.keys(PANELS))("draws %s beside the list, for either width", async (one) => {
  const [kind, view] = one.split(".") as [PanelStackEntry["kind"], string];
  search = `p=${kind}:${NAMES[kind]}.${view}`;
  for (const phone of [false, true])
    expect((await drawn(phone)).match(/<section [^>]*class="panel[ "]/g)?.length).toBeGreaterThan(
      1,
    );
  expect(errors.mock.calls).toEqual([]);
});

it("has the listing the server read in it, for either width", async () => {
  search = `p=listing:${ID}.summary`;
  const client = new QueryClient();
  client.setQueryData(listingPanelKey(ID), VIEW);
  const first: FirstRead = {
    of: { kind: "listing", id: ID, view: "summary" },
    state: Promise.resolve(dehydrate(client)),
  };
  for (const phone of [false, true])
    expect(await drawn(phone, first)).toContain("12억 3,456만 7,000원");
  expect(errors.mock.calls).toEqual([]);
});

it("has the listings the server read in its list, for either width", async () => {
  search = "";
  const here = { filters: {}, sort: "newest", box: CAPITAL } as const;
  const client = new QueryClient();
  client.setQueryData(listingsQuery(here).queryKey, {
    pages: [{ items: [VIEW], next_page_token: null }],
    pageParams: [""],
  });
  client.setQueryData(listingCountQuery(here).queryKey, { count: 1, more: false, locked_count: 0 });
  const first: FirstRead = { of: "list", state: Promise.resolve(dehydrate(client)) };
  for (const phone of [false, true]) {
    const page = await drawn(phone, first);
    expect(page).toContain("수도권 매물 1개");
    expect(page).toContain("12억 3,456만");
  }
  expect(errors.mock.calls).toEqual([]);
});
