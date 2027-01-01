"use client";

import { PlatformError } from "@perfectory/platform";
import {
  agreeToDealBrokerage,
  answerDealListing,
  changeDealRequest,
  type DealNotice,
  type DealRequest,
  type DealRequestChange,
  type DealRequestDetail,
  dealNotice,
  endDealRequest,
  myDealRequest,
  myDealRequests,
  type NewDealAnswer,
  type NewDealRequest,
  newDealRequest,
  type PageDealRequest,
  seeDealListings,
  stillLooking,
} from "@perfectory/platform/member";
import { unreadNotificationsQueryKey } from "@perfectory/platform/member/query";
import { type Read, useWhole } from "@perfectory/ui/read";
import { type Once, shownIn } from "@perfectory/ui/send";
import {
  infiniteQueryOptions,
  type QueryClient,
  queryOptions,
  useQueryClient,
} from "@tanstack/react-query";
import { useEffect } from "react";
import { useSend } from "@/lib/send";
import { TALKS_KEY } from "./talks-key";

const DEALS_KEY = ["deals"] as const;
const dealKey = (id: string) => ["deal", id] as const;
const at = (request_id: string) => ({ path: { request_id } });
const refused = (error: unknown, status: number) =>
  error instanceof PlatformError && error.status === status;

/** 내 의뢰들, 새것부터 한 쪽씩. */
export const dealsQuery = infiniteQueryOptions({
  queryKey: DEALS_KEY,
  queryFn: async ({ pageParam, signal }) =>
    (await myDealRequests({ signal, query: pageParam ? { page_token: pageParam } : {} })).data,
  initialPageParam: null as string | null,
  getNextPageParam: (page) => page.next_page_token,
  refetchOnWindowFocus: true,
});

/** 내 의뢰 가운데 처음 맞는 하나. 앞의 쪽에 없으면 이어서 찾아요. `asked` 가 아니면 묻지 않아요. */
export function useMyDeal(
  is: (deal: DealRequest) => boolean,
  asked: boolean,
): Read<DealRequest | undefined> {
  const found = (pages: readonly PageDealRequest[] = []) =>
    pages.flatMap(({ items }) => items).find(is);
  return useWhole(asked ? dealsQuery : null, (pages) => Boolean(found(pages))).map(found);
}

/** 의뢰 하나와 받은 매물들. 내 것이 아니거나 없으면 null. */
export const dealQuery = (id: string) =>
  queryOptions({
    queryKey: dealKey(id),
    queryFn: async ({ signal }): Promise<DealRequestDetail | null> => {
      try {
        return (await myDealRequest({ ...at(id), signal })).data;
      } catch (error) {
        if (refused(error, 404)) return null;
        throw error;
      }
    },
    refetchOnWindowFocus: true,
  });

/** 의뢰하기 전에 보이는 중개법인과 요율. `listing` 은 맡기려는 매물이에요. 아직 받지 않으면 null. */
export const dealNoticeQuery = (listing_id?: string) =>
  queryOptions({
    queryKey: ["deal-notice", listing_id ?? null],
    queryFn: async ({ signal }): Promise<DealNotice | null> =>
      (await dealNotice({ signal, query: listing_id ? { listing_id } : {} })).data.notice,
    staleTime: 60_000,
  });

/** 고친 의뢰를 그 자리에 두고, 그 의뢰가 적힌 다른 것들을 다시 읽어요. */
function changed(client: QueryClient, detail: DealRequestDetail): void {
  client.setQueryData(dealKey(detail.request.request_id), detail);
  for (const queryKey of [DEALS_KEY, TALKS_KEY, unreadNotificationsQueryKey()]) {
    void client.invalidateQueries({ queryKey });
  }
}

/** 새로 의뢰하는 일. 답을 못 받아 같은 `headers` 로 다시 보내도 의뢰는 하나예요. */
export function useNewDeal() {
  const client = useQueryClient();
  return async (body: NewDealRequest, headers: Once): Promise<DealRequestDetail> => {
    const { data } = await newDealRequest({ body, headers });
    changed(client, data);
    return data;
  };
}

/** 이미 한 의뢰를 바꾸는 일. 안 됐으면 다른 곳에서 먼저 바뀐 것일 수 있어 지금 모습을 다시 읽어요. */
async function change(
  client: QueryClient,
  id: string,
  asked: Promise<{ data: DealRequestDetail }>,
): Promise<DealRequestDetail> {
  try {
    const { data } = await asked;
    changed(client, data);
    return data;
  } catch (error) {
    void client.invalidateQueries({ queryKey: dealKey(id) });
    throw error;
  }
}

/** 의뢰의 내용을 고치는 일. */
export function useChangeDeal() {
  const client = useQueryClient();
  return ({ request_id: id, version }: DealRequest, body: DealRequestChange) =>
    change(
      client,
      id,
      changeDealRequest({ ...at(id), body, headers: { "If-Match": `"${version}"` } }),
    );
}

/** 바뀐 약관이나 요율에 다시 동의하는 일. */
export function useAgreeAgain(id: string) {
  const client = useQueryClient();
  return (notice_version: number, headers: Once) =>
    change(client, id, agreeToDealBrokerage({ ...at(id), body: { notice_version }, headers }));
}

/** 받은 매물에 답해요. `broker` 는 회원이 본 요율의 판(`notice_version`)과 함께예요. */
export function useAnswerDeal(id: string) {
  const client = useQueryClient();
  return useSend({
    send: async (body: NewDealAnswer, headers) =>
      (await answerDealListing({ ...at(id), body, headers })).data,
    done: (detail) => changed(client, detail),
    shows: ({ listing_id, answer }) => [
      shownIn(
        dealQuery(id).queryKey,
        (now) =>
          now && {
            ...now,
            listings: now.listings.map((one) =>
              one.listing_id === listing_id ? { ...one, answer } : one,
            ),
          },
      ),
    ],
    tells: "apart",
  });
}

/** 아직 찾는다고 알리거나 그만둬요. */
export function useDealAct(id: string) {
  const client = useQueryClient();
  return useSend({
    send: (act: "still" | "end", headers) =>
      change(client, id, (act === "still" ? stillLooking : endDealRequest)({ ...at(id), headers })),
    shows: "after",
    tells: "apart",
  });
}

/** 받은 매물을 보았다고 알려요. 이 화면의 「새 매물」은 나갈 때까지 남아요. */
export function useSeeDeal(id: string, fresh: number): void {
  const client = useQueryClient();
  useEffect(() => {
    if (fresh === 0) return;
    seeDealListings(at(id))
      .then(() => {
        void client.invalidateQueries({ queryKey: DEALS_KEY });
        void client.invalidateQueries({ queryKey: unreadNotificationsQueryKey() });
      })
      // 다음에 열 때 다시 알려요.
      .catch(() => {});
  }, [client, id, fresh]);
}
