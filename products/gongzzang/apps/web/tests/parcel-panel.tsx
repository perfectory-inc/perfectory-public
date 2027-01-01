/** The panels of a parcel's place (`screens/find/`), each read already answered or answered by a stand-in. */

import { LostReads } from "@perfectory/ui/read";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { afterEach, vi } from "vitest";
import { FactWords } from "@/features/parcel/fact-words";
import { FACTS } from "@/features/parcel/facts";
import {
  type Edition,
  editionQuery,
  type Parcel,
  parcelQuery,
  type Unit,
  unitPricesQuery,
  unitsQuery,
} from "@/lib/parcels/parcel";
import BuildingPanel from "@/screens/find/building-panel";
import ParcelPanel from "@/screens/find/parcel-panel";
import SalePanel from "@/screens/find/sale-panel";
import TradesPanel from "@/screens/find/trades-panel";
import { editionOf } from "./parcels";
import { words } from "./show";

/** What was opened from a panel, newest last. */
const opened = vi.hoisted(() => [] as { kind: string; id: string; view: string }[]);
vi.mock("@/lib/panel/use-panel-stack", () => ({
  usePanelStack: () => ({
    stack: { v: 1, entries: [] },
    push: (entry: (typeof opened)[number]) => opened.push(entry),
    pop: () => {},
    truncate: () => {},
    rename: () => {},
  }),
}));
vi.mock("next/navigation", () => ({ usePathname: () => "/listings" }));

export { opened };

/** What is asked beside a parcel's own answer, and answered with nothing of it. */
const NOTHING: Record<string, unknown> = {
  listings: { items: [], next_page_token: null },
  nearby: null,
};

// Named here, not by the test: a panel imported before the mock above would have the real address.
const PANELS = {
  building: BuildingPanel,
  parcel: ParcelPanel,
  sale: SalePanel,
  trades: TradesPanel,
};

export type Fetcher = (url: string) => Promise<Response>;
const MISSING: Fetcher = async () => new Response(null, { status: 404 });
/** A 법정동 where nothing sold: what a test that says nothing of the deals is answered. */
const NOTHING_SOLD = { regions: [], years: [], zones: { groups: [] }, deals: [] };

/** What a panel asks beside the parcel. What is left out has nothing; `undefined` is really read, from `fetcher`. */
interface Beside {
  readonly listings?: unknown;
  readonly nearby?: unknown;
  readonly units?: readonly Unit[] | undefined;
  /** Each building's, by its number in the register. */
  readonly prices?: readonly (readonly [string | null, ReadonlyMap<string, unknown>])[];
  readonly edition?: Edition | undefined;
  readonly fetcher?: Fetcher;
}

/** One panel of `land`, as its door opens it (`screens/find/opened.tsx`): `of` is what follows the parcel's name in its address. */
export function renderFound(
  panel: keyof typeof PANELS,
  land: Parcel,
  of?: string,
  { fetcher = MISSING, prices = [], ...beside }: Beside = {},
): void {
  vi.stubGlobal("fetch", async (input: RequestInfo | URL) => {
    const url = String(input instanceof Request ? input.url : input);
    const answer = await fetcher(url);
    return answer.status === 404 && url.includes("/v1/deals")
      ? Response.json(NOTHING_SOLD)
      : answer;
  });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const told = { ...NOTHING, units: [], edition: editionOf({}), ...beside };
  const tell = (key: readonly unknown[], answer: unknown) => {
    if (answer !== undefined) client.setQueryData(key, answer);
  };
  for (const name of [land.place_id, land.pnu]) tell(parcelQuery(name).queryKey, land);
  tell(unitsQuery(land.place_id).queryKey, told.units);
  tell(editionQuery.queryKey, told.edition);
  for (const [building, each] of prices) {
    tell(unitPricesQuery(land.place_id, building).queryKey, each);
  }
  for (const { id, query } of FACTS) {
    if (query) tell(query(land).queryKey, told[id as "listings" | "nearby"]);
  }
  const One = PANELS[panel];
  render(
    <QueryClientProvider client={client}>
      <NextIntlClientProvider locale="ko" timeZone="Asia/Seoul" messages={words}>
        <FactWords>
          <LostReads>
            <One parcel={land} of={of} />
          </LostReads>
        </FactWords>
      </NextIntlClientProvider>
    </QueryClientProvider>,
  );
}

export const renderParcel = (land: Parcel, beside?: Beside): void =>
  renderFound("parcel", land, undefined, beside);

afterEach(() => {
  opened.length = 0;
  vi.unstubAllGlobals();
});

const rows = () =>
  screen.queryAllByRole("button").filter((button) => button.querySelector(".accordion__words"));

/** The folded rows as they stand, each its title and its gist. */
export const folds = (): (string | null | undefined)[][] =>
  rows().map((row) =>
    [...(row.querySelector(".accordion__words")?.children ?? [])].map((it) => it.textContent),
  );

/** The titles alone. */
export const folded = () => folds().map(([title]) => title);

/** Unfolds the row called `title`. */
export function unfold(title: string): void {
  const row = rows().find((one) => one.textContent?.startsWith(title));
  if (!row) throw new Error(`no row ${title}`);
  fireEvent.click(row);
}
