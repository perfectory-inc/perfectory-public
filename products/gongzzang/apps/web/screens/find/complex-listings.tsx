/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, PanelSection, PressCard, SegmentedControl, Stack, Text } from "@perfectory/ui";
import { type Pages, type Read, usePages } from "@perfectory/ui/read";
import { infiniteQueryOptions } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { type ReactNode, useState } from "react";
import { useAside } from "@/lib/aside";
import type { ListingFilters } from "@/lib/listings/filters";
import { fetchListingPage } from "@/lib/listings/platform";
import { countOf, countText } from "@/lib/listings/use-listings";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { Failed, ReadPart } from "../frame/read-panel";
import { useListingCard } from "./listing-card";

/** 처음에 보이는 매물. */
const FIRST = 4;
const DEALS = ["all", "sale", "lease"] as const;
type Deal = (typeof DEALS)[number];
type Page = Awaited<ReturnType<typeof fetchListingPage>>;

const inside = (ids: readonly string[], deal: Deal): ListingFilters => ({
  enclosing_complex_id: ids,
  ...(deal !== "all" && { deal_type: [deal] }),
});

/** 단지 안에 나온 매물과, 모두 몇 개인지. */
const insideQuery = (ids: readonly string[], deal: Deal) =>
  infiniteQueryOptions({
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

/** 단지 안에 나온 매물의 수. */
export const useComplexListingCount = (ids: readonly string[]) =>
  useAside(usePages(insideQuery(ids, "all")).map(countOf), "count");

/** 단지 안 매물. */
export function ComplexListings({ ids }: { readonly ids: readonly string[] }): React.ReactElement {
  const t = useTranslations("find.complex.listings");
  const [deal, setDeal] = useState<Deal>("all");
  // 못 읽었다는 말은 아래의 목록이 해요.
  const unsaid = () => null;
  const read = usePages(insideQuery(ids, deal));
  const count = read.match({ waiting: unsaid, lost: unsaid, read: countOf });
  const said = count ? countText(count) : undefined;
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
      <Listed key={deal} read={read} deal={deal} said={said} />
    </PanelSection>
  );
}

/** 처음 몇 개, 누르면 모두. 나온 것이 없으면 없다고 말해요. */
function Listed({
  read,
  deal,
  said,
}: {
  readonly read: Read<Pages<Page>>;
  readonly deal: Deal;
  readonly said: string | undefined;
}) {
  const t = useTranslations("find.complex.listings");
  const { push } = usePanelStack();
  const cardOf = useListingCard({ inComplex: true });
  const [all, setAll] = useState(false);
  const viewsOf = (pages: readonly Page[]) => pages.flatMap(({ items }) => items);
  const list = (pages: readonly Page[], end: ReactNode) => (
    <Stack gap="24">
      {viewsOf(pages)
        .slice(0, all ? undefined : FIRST)
        .map((view) => {
          const { id, ...card } = cardOf(view, {
            onPress: () => push({ kind: "listing", id: view.listing.listing_id, view: "summary" }),
          });
          return <PressCard key={id} {...card} flat />;
        })}
      {end}
    </Stack>
  );
  const button = (onPress: () => void, busy = false) => (
    <Button block color="neutral" variant="weak" loading={busy} onPress={onPress}>
      {all || !said ? t("more") : t("all", { count: said })}
    </Button>
  );
  const showAll = () => setAll(true);
  return (
    <ReadPart read={read}>
      {(listed) =>
        listed.match<ReactNode>({
          whole: (pages) => {
            const { length } = viewsOf(pages);
            if (length > 0) return list(pages, !all && length > FIRST && button(showAll));
            return (
              <Text as="p" typography="body-small" color="tertiary">
                {t(`none.${deal}`)}
              </Text>
            );
          },
          more: (pages, next, busy) => list(pages, button(all ? next : showAll, busy)),
          lost: (pages, again) => list(pages, <Failed lost={{ error: null, again }} />),
        })
      }
    </ReadPart>
  );
}
