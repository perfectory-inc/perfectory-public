/** The panels of a parcel's place (`screens/find/`), each read already answered or answered by a stand-in. */

import { LostReads } from "@perfectory/ui/read";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { afterEach, vi } from "vitest";
import { FactWords } from "@/features/parcel/fact-words";
import { FACTS } from "@/features/parcel/facts";
import {
  dongQuery,
  type ParcelDocument,
  parcelQuery,
  parseParcelDocument,
} from "@/lib/api/parcels";
import { useAside } from "@/lib/aside";
import { useParcel } from "@/lib/parcels/place";
import BuildingPanel from "@/screens/find/building-panel";
import ParcelPanel from "@/screens/find/parcel-panel";
import SalePanel from "@/screens/find/sale-panel";
import TradesPanel from "@/screens/find/trades-panel";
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

/** Repository-reserved synthetic number (99999 range, public-repository-safety). */
export const PNU = "9999900000100120003";

export function parcel(extra: Record<string, unknown> = {}): ParcelDocument {
  return parseParcelDocument({
    schema_version: "foundation-platform.parcel_by_pnu_profile.v1",
    pnu: PNU,
    ...extra,
  });
}

/** What each fact answers for a parcel with nothing of it; the rest answer null. */
const NOTHING: Record<string, unknown> = {
  buildings: { buildings: [], unlinked_units: [] },
  listings: { items: [], next_page_token: null },
  publicAuction: { rounds: [] },
};

// Named here, not by the test: a panel imported before the mock above would have the real address.
const PANELS = {
  building: BuildingPanel,
  parcel: ParcelPanel,
  sale: SalePanel,
  trades: TradesPanel,
};

/** The panel as its door opens it (`screens/find/opened.tsx`): its place read beside it. */
function Opened({ panel, id }: { panel: keyof typeof PANELS; id: string }) {
  const One = PANELS[panel];
  return <One id={id} place={useAside(useParcel(PNU).place, "place")} />;
}

type Fetcher = (url: string) => Promise<Response>;
const MISSING: Fetcher = async () => new Response(null, { status: 404 });
/** A 법정동 where nothing sold: what a test that says nothing of the deals is answered. */
const NOTHING_SOLD = { regions: [], years: [], zones: { groups: [] }, deals: [] };

/**
 * One panel, open on `id`, with each fact of the parcel already answered: with `answers[<fact>]`, else with nothing. A fact answered
 * `undefined` is really read, from `fetcher`. `dong` is what the region registry calls its 법정동 today.
 */
export function renderFound(
  panel: keyof typeof PANELS,
  id: string,
  answers: Record<string, unknown> = {},
  {
    data = parcel(),
    dong,
    fetcher = MISSING,
  }: { data?: ParcelDocument; dong?: string; fetcher?: Fetcher } = {},
): void {
  vi.stubGlobal("fetch", async (input: RequestInfo | URL) => {
    const url = String(input instanceof Request ? input.url : input);
    const answer = await fetcher(url);
    return answer.status === 404 && url.includes("/v1/deals")
      ? Response.json(NOTHING_SOLD)
      : answer;
  });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const unknown = Object.keys(answers).filter((id) => !FACTS.some((fact) => fact.id === id));
  if (unknown.length > 0) throw new Error(`the panel has no fact ${unknown.join(", ")}`);
  const told = { ...NOTHING, ...answers };
  client.setQueryData(parcelQuery(PNU).queryKey, data);
  if (dong) client.setQueryData([...dongQuery(PNU).queryKey], { full_name: dong });
  for (const { id, query } of FACTS) {
    client.setQueryData(query(PNU).queryKey, id in told ? told[id] : null);
  }
  render(
    <QueryClientProvider client={client}>
      <NextIntlClientProvider locale="ko" timeZone="Asia/Seoul" messages={words}>
        <FactWords>
          <LostReads>
            <Opened panel={panel} id={id} />
          </LostReads>
        </FactWords>
      </NextIntlClientProvider>
    </QueryClientProvider>,
  );
}

export const renderParcel = (
  data: ParcelDocument,
  answers: Record<string, unknown> = {},
  fetcher: Fetcher = MISSING,
): void => renderFound("parcel", PNU, answers, { data, fetcher });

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
