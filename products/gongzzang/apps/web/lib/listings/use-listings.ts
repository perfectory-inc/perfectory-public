"use client";
import { formatNumber } from "@perfectory/korean";
import { type Pages, Read, usePages } from "@perfectory/ui/read";
import { CAPITAL, listingsQuery, saysNoPlace } from "@/lib/listings/asks";
import type { ListingCount, ListingPage } from "@/lib/listings/platform";
import { useFind } from "@/lib/listings/use-find";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { useMapStore } from "@/stores/map";

/** 어디를 볼지 알기 전에는 묻지 않아요. */
const orWait = <T>(asked: T | undefined): Read<T> =>
  asked === undefined ? Read.waiting : Read.of(asked);

/** 목록이 보는 네모. 지도가 말하기 전에도, 주소도 열린 판도 어디인지 말하지 않으면 수도권이에요. */
function useBox(): string | null | undefined {
  const find = useFind();
  const { stack } = usePanelStack();
  const box = useMapStore((state) => state.box);
  const fresh = useMapStore((state) => state.spot === null);
  if (box !== undefined) return box;
  return fresh && stack.entries.length === 0 && saysNoPlace(find) ? CAPITAL : undefined;
}

/** 지도에 보이는 곳이 아니라 수도권의 매물을 보이고 있어요. */
export const useInCapital = (): boolean => useBox() === CAPITAL;

/** 지도에 보이는 곳에서 주소의 조건에 맞는 매물. 지도를 옮기는 동안은 앞의 것이 남아 있어요. */
export function useListings(): Read<Pages<ListingPage>> {
  const { filters, sort } = useFind();
  const box = useBox();
  return usePages(box === undefined ? null : listingsQuery({ filters, sort, box })).flatMap(orWait);
}

const ofFirst = ([first]: readonly ListingPage[]): ListingCount | null => first?.count ?? null;

/** 모두 몇 개인지. 목록의 첫 쪽이 함께 말해요. */
export const countOf = (listed: Pages<ListingPage>): ListingCount | null =>
  listed.match({ whole: ofFirst, more: ofFirst, lost: ofFirst });

/** 그 매물이 몇 개인지. 목록을 읽은 답에 있어 따로 묻지 않아요. */
export const useListingCount = (): Read<ListingCount | null> => useListings().map(countOf);

/** 「매물 {개수}」에 들어갈 글. 서비스는 1,000에서 세기를 멈춰요. */
export const countText = ({ count, more }: { count: number; more: boolean }): string =>
  more ? "999+" : formatNumber(count);
