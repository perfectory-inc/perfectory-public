"use client";
import { formatNumber } from "@perfectory/korean";
import { type Pages, Read, usePages, useRead } from "@perfectory/ui/read";
import { infiniteQueryOptions, keepPreviousData, queryOptions } from "@tanstack/react-query";
import { toCql2 } from "@/lib/listings/filters";
import { fetchListingCount, fetchListingPage } from "@/lib/listings/platform";
import { useFind } from "@/lib/listings/use-find";
import { useMapStore } from "@/stores/map";

type Page = Awaited<ReturnType<typeof fetchListingPage>>;
type Count = Awaited<ReturnType<typeof fetchListingCount>>;
/** 어디를 볼지 알기 전에는 묻지 않아요. */
const orWait = <T>(asked: T | undefined): Read<T> =>
  asked === undefined ? Read.waiting : Read.of(asked);

/** 지도에 보이는 곳에서 주소의 조건에 맞는 매물. 지도를 옮기는 동안은 앞의 것이 남아 있어요. */
export function useListings(): { readonly list: Read<Pages<Page>>; readonly count: Read<Count> } {
  const { filters, sort } = useFind();
  const box = useMapStore((state) => state.box);
  const asked = [box ?? "", toCql2(filters) ?? ""];
  const wanted = { filters, ...(box && { box }) };
  const list = usePages(
    box === undefined
      ? null
      : infiniteQueryOptions({
          queryKey: ["listings", sort, ...asked],
          queryFn: ({ pageParam, signal }) =>
            fetchListingPage(wanted, { sort, ...(pageParam && { page_token: pageParam }) }, signal),
          initialPageParam: "",
          getNextPageParam: (last) => last.next_page_token ?? undefined,
          placeholderData: keepPreviousData,
        }),
  );
  const count = useRead(
    box === undefined
      ? null
      : queryOptions({
          queryKey: ["listing-count", ...asked],
          queryFn: ({ signal }) => fetchListingCount(wanted, signal),
          placeholderData: keepPreviousData,
        }),
  );
  return { list: list.flatMap(orWait), count: count.flatMap(orWait) };
}

/** 「매물 {개수}」에 들어갈 글. 서비스는 1,000에서 세기를 멈춰요. */
export const countText = ({ count, more }: { count: number; more: boolean }): string =>
  more ? "999+" : formatNumber(count);
