import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import { NextIntlClientProvider } from "next-intl";
import { afterEach, vi } from "vitest";
import { FactWords } from "@/features/parcel/fact-words";
import { FACTS } from "@/features/parcel/facts";
import { ParcelPanel } from "@/features/parcel/panel";
import { type ParcelDocument, parseParcelDocument } from "@/lib/api/parcels";
import koMessages from "@/lib/i18n/ko.json";
import listingMessages from "@/lib/i18n/messages/listings.ko.json";

vi.mock("@/lib/panel/use-panel-stack", () => ({ usePanelStack: () => ({ push: vi.fn() }) }));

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
  listings: { listings: [], number_matched: 0, next: null },
  publicAuction: [],
};

/**
 * The panel of `data`, each fact already answered: with `answers[<fact>]`, else with nothing. A fact answered
 * `undefined` is really read, from `fetcher`.
 */
export function renderParcel(
  data: ParcelDocument,
  answers: Record<string, unknown> = {},
  fetcher: (url: string) => Promise<Response> = async () => new Response(null, { status: 404 }),
): void {
  vi.stubGlobal("fetch", (input: RequestInfo | URL) =>
    fetcher(String(input instanceof Request ? input.url : input)),
  );
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const unknown = Object.keys(answers).filter((id) => !FACTS.some((fact) => fact.id === id));
  if (unknown.length > 0) throw new Error(`the panel has no fact ${unknown.join(", ")}`);
  const told = { ...NOTHING, ...answers };
  for (const { id, query } of FACTS) {
    client.setQueryData(query(PNU).queryKey, id in told ? told[id] : null);
  }
  render(
    <QueryClientProvider client={client}>
      <NextIntlClientProvider locale="ko" messages={{ ...koMessages, ...listingMessages }}>
        <FactWords>
          <ParcelPanel entry={{ kind: "parcel", id: PNU, view: "summary" }} data={data} />
        </FactWords>
      </NextIntlClientProvider>
    </QueryClientProvider>,
  );
}

afterEach(() => vi.unstubAllGlobals());

/** The section tabs, as they stand. */
export const anchors = () =>
  within(screen.queryByRole("navigation", { name: "구획" }) ?? document.createElement("nav"))
    .queryAllByRole("button")
    .map((button) => button.textContent);

/** The bottom bar, as it stands: only 필지정보 has none. */
export const categories = () =>
  within(
    screen.queryByRole("navigation", { name: "필지 정보 갈래" }) ?? document.createElement("nav"),
  )
    .queryAllByRole("button")
    .map((button) => button.textContent);
