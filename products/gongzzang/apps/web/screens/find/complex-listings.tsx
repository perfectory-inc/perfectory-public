/** @jsxImportSource @perfectory/ui */
"use client";

import {
  Button,
  PanelSection,
  PressCard,
  SegmentedControl,
  Skeleton,
  Stack,
  Text,
} from "@perfectory/ui";
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import findComplexListWords from "@/lib/i18n/messages/find-complex-list.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import type { ListingFilters } from "@/lib/listings/filters";
import { fetchListingCount, fetchListingPage } from "@/lib/listings/platform";
import { countText } from "@/lib/listings/use-listings";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { useListingCard } from "./listing-card";
import { Failed } from "./listing-list";

const useTranslations = translationsFrom(findComplexListWords);

/** 처음에 보이는 매물. */
const FIRST = 4;
const DEALS = ["all", "sale", "lease"] as const;
type Deal = (typeof DEALS)[number];

const inside = (ids: readonly string[], deal: Deal): ListingFilters => ({
  enclosing_complex_id: ids,
  ...(deal !== "all" && { deal_type: [deal] }),
});

/** 단지 안에 나온 매물의 수. */
export const useComplexListingCount = (ids: readonly string[], deal: Deal = "all") =>
  useQuery({
    queryKey: ["panel", "complex", "listing-count", ids.join(","), deal],
    queryFn: ({ signal }) => fetchListingCount({ filters: inside(ids, deal) }, signal),
    staleTime: 60_000,
  }).data;

/** 단지 안 매물. */
export function ComplexListings({ ids }: { readonly ids: readonly string[] }): React.ReactElement {
  const t = useTranslations("find.complex.listings");
  const [deal, setDeal] = useState<Deal>("all");
  const count = useComplexListingCount(ids, deal);
  const said = count && countText(count);
  return (
    <PanelSection
      id="listings"
      title={said ? t("count", { count: said }) : t("title")}
      side={
        <SegmentedControl
          label={t("deal")}
          value={deal}
          onChange={setDeal}
          items={DEALS.map((value) => ({ value, label: t(`deals.${value}`) }))}
        />
      }
    >
      <Listed key={deal} ids={ids} deal={deal} said={said} />
    </PanelSection>
  );
}

/** 처음 몇 개, 누르면 모두. 나온 것이 없으면 없다고 말하고, 읽지 못하면 다시 물을 수 있어요. */
function Listed({
  ids,
  deal,
  said,
}: {
  readonly ids: readonly string[];
  readonly deal: Deal;
  readonly said: string | undefined;
}) {
  const t = useTranslations("find.complex.listings");
  const { push } = usePanelStack();
  const cardOf = useListingCard({ inComplex: true });
  const [all, setAll] = useState(false);
  const read = useInfiniteQuery({
    queryKey: ["panel", "complex", "listings", ids.join(","), deal],
    queryFn: ({ pageParam, signal }) =>
      fetchListingPage(
        { filters: inside(ids, deal) },
        { ...(pageParam && { page_token: pageParam }) },
        signal,
      ),
    initialPageParam: "",
    getNextPageParam: (last) => last.next_page_token ?? undefined,
    staleTime: 60_000,
  });
  if (read.isPending) return <Skeleton size="block" />;
  if (read.isLoadingError) return <Failed again={() => void read.refetch()} />;
  const views = read.data.pages.flatMap(({ items }) => items);
  if (views.length === 0) {
    return (
      <Text as="p" typography="body-small" color="tertiary">
        {t(`none.${deal}`)}
      </Text>
    );
  }
  const shown = all ? views : views.slice(0, FIRST);
  const more = () => {
    if (all) void read.fetchNextPage();
    setAll(true);
  };
  return (
    <Stack gap="24">
      {shown.map((view) => {
        const { id, ...card } = cardOf(view, {
          onPress: () => push({ kind: "listing", id: view.listing.listing_id, view: "summary" }),
        });
        return <PressCard key={id} {...card} flat />;
      })}
      {(shown.length < views.length || read.hasNextPage) && (
        <Button
          block
          color="neutral"
          variant="weak"
          loading={read.isFetchingNextPage}
          onPress={more}
        >
          {all || !said ? t("more") : t("all", { count: said })}
        </Button>
      )}
    </Stack>
  );
}
