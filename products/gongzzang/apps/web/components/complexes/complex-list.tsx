"use client";
import { QueryState, Separator, Skeleton } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { Fragment, useRef } from "react";
import { ComplexFilterBar } from "@/components/complexes/complex-filter-bar";
import { ComplexPager } from "@/components/complexes/complex-pager";
import { ComplexRow } from "@/components/complexes/complex-row";
import { ComplexSearchBar } from "@/components/complexes/complex-search-bar";
import { COMPLEX_PAGE_SIZE, type ComplexesResponse } from "@/lib/complexes/api";
import { useComplexFilters } from "@/lib/complexes/use-complex-filters";
import { useComplexesQuery } from "@/lib/complexes/use-complexes-query";

const SKELETON_KEYS = ["sk-0", "sk-1", "sk-2", "sk-3", "sk-4", "sk-5", "sk-6", "sk-7"] as const;

/**
 * The industrial-complex list: search box, filters, rows, pager.
 *
 * Header, filter bar and list follow `app/(authenticated)/listings/page.tsx` — same header/filter/
 * list stacking, same tokens, no new design vocabulary.
 */
export function ComplexList() {
  const t = useTranslations("complexes");
  const { filters, setSearch, patch, goToPage } = useComplexFilters();
  const query = useComplexesQuery(filters);
  const page = query.data;
  // The facet does not depend on the filters, so the last one stays while the next page loads.
  const sidoFacet = useRef<ComplexesResponse["sido_facet"]>([]);
  if (page) sidoFacet.current = page.sido_facet;

  return (
    <div className="flex h-full flex-col bg-canvas">
      <header className="flex items-center justify-between gap-6 px-6 py-4">
        <h1 className="whitespace-nowrap text-title-lg font-semibold text-ink">
          {t("page.title")}
        </h1>
        <div className="max-w-md flex-1">
          <ComplexSearchBar value={filters.q} onSearch={setSearch} />
        </div>
      </header>
      <Separator />
      <ComplexFilterBar
        filters={filters}
        total={page?.total}
        shown={page?.complexes.length ?? 0}
        sidoFacet={sidoFacet.current}
        onPatch={patch}
      />
      <Separator />
      <div className="flex-1 overflow-y-auto">
        <QueryState
          read={query}
          failed={t("errors.fetchFailed")}
          empty={t("empty")}
          isEmpty={({ complexes }) => complexes.length === 0}
          loading={
            <div className="flex flex-col gap-3">
              {SKELETON_KEYS.map((key) => (
                <Skeleton key={key} className="h-14 w-full" />
              ))}
            </div>
          }
          className="p-5"
        >
          {(shown) => <ComplexPage page={shown} onGoToPage={goToPage} />}
        </QueryState>
      </div>
    </div>
  );
}

function ComplexPage({
  page,
  onGoToPage,
}: {
  page: ComplexesResponse;
  onGoToPage: (page: number) => void;
}) {
  const pageCount = Math.max(1, Math.ceil(page.total / COMPLEX_PAGE_SIZE));

  return (
    <>
      <ul className="flex flex-col">
        {page.complexes.map((complex, index) => (
          <Fragment key={complex.official_complex_code}>
            {index > 0 && <Separator />}
            <li>
              <ComplexRow item={complex} />
            </li>
          </Fragment>
        ))}
      </ul>
      <Separator />
      <ComplexPager page={page.page} pageCount={pageCount} onGoToPage={onGoToPage} />
    </>
  );
}
