"use client";

import { useTranslations } from "next-intl";
import { useState } from "react";
import { FilterBar } from "@/components/listings/filter-bar";
import { ListingCardList } from "@/components/listings/listing-card-list";
import { ListingMap } from "@/components/listings/listing-map";
import { useListingCount } from "@/lib/listings/use-listings-query";
import { useListingsStore } from "@/stores/listings";

const VIEWS = ["map", "list", "filters"] as const;

/**
 * The filters over the map and its list. A phone shows one of the three at a time, the list and the filters laid over
 * the map: a map that is hidden loses its size.
 */
export function ListingsBrowse({ naverMapsClientId }: { naverMapsClientId: string }) {
  const t = useTranslations("listings.page.views");
  const [view, setView] = useState<(typeof VIEWS)[number]>("map");
  const listed = useListingCount();
  const filtered = useListingsStore((state) => Object.keys(state.filters).length);
  const counts = { map: undefined, list: listed, filters: filtered || undefined };
  const over = (name: (typeof VIEWS)[number]) =>
    `overflow-y-auto bg-canvas max-md:z-10 max-md:[grid-area:1/1] ${view === name ? "" : "max-md:hidden"}`;
  return (
    <>
      <div className="grid min-h-0 flex-1 grid-cols-1 grid-rows-1 md:grid-cols-[1fr_420px] md:grid-rows-[auto_minmax(0,1fr)]">
        <section
          aria-label={t("filters")}
          className={`border-b border-hairline md:col-span-2 ${over("filters")}`}
        >
          <FilterBar onShow={() => setView("list")} />
        </section>
        <section aria-label={t("map")} className="relative min-h-0 max-md:[grid-area:1/1]">
          <ListingMap naverMapsClientId={naverMapsClientId} />
        </section>
        <aside aria-label={t("list")} className={`border-l border-hairline ${over("list")}`}>
          <ListingCardList />
        </aside>
      </div>
      <nav
        aria-label={t("label")}
        className="grid shrink-0 grid-cols-3 border-t border-hairline md:hidden"
      >
        {VIEWS.map((name) => (
          <button
            key={name}
            type="button"
            aria-pressed={view === name}
            onClick={() => setView(name)}
            className={`border-t-2 py-3 text-body-sm ${
              view === name ? "border-ink font-semibold text-ink" : "border-transparent text-muted"
            }`}
          >
            {t(name)}
            {counts[name] !== undefined && ` ${counts[name].toLocaleString("ko-KR")}`}
          </button>
        ))}
      </nav>
    </>
  );
}
