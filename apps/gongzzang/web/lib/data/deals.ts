"use client";

import { PlatformError } from "@perfectory/platform";
import {
  agreeToDealBrokerage,
  answerDealListing,
  changeDealRequest,
  type DealAnswer,
  type DealNotice,
  type DealRequest,
  type DealRequestChange,
  type DealRequestDetail,
  dealNotice,
  endDealRequest,
  myDealRequest,
  myDealRequests,
  type NewDealRequest,
  newDealRequest,
  type PageDealRequest,
  seeDealListings,
  stillLooking,
} from "@perfectory/platform/member";
import { unreadNotificationsQueryKey } from "@perfectory/platform/member/query";
import { type Read, useWhole } from "@perfectory/ui/read";
import {
  infiniteQueryOptions,
  type QueryClient,
  queryOptions,
  useMutation,
  useQueryClient,
} from "@tanstack/react-query";
import { useEffect, useRef } from "react";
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

/** 새로 의뢰해요. 답을 못 받아 같은 것을 다시 보내도 의뢰는 하나예요. */
export function useNewDeal() {
  const client = useQueryClient();
  const sent = useRef({ body: "", key: "" });
  return useMutation({
    mutationFn: async (body: NewDealRequest) => {
      const now = JSON.stringify(body);
      if (sent.current.body !== now) sent.current = { body: now, key: crypto.randomUUID() };
      const headers = { "Idempotency-Key": sent.current.key };
      return (await newDealRequest({ body, headers })).data;
    },
    onSuccess: (detail) => changed(client, detail),
  });
}

export function useChangeDeal() {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async ({
      of,
      body,
    }: {
      readonly of: DealRequest;
      readonly body: DealRequestChange;
    }) =>
      (
        await changeDealRequest({
          ...at(of.request_id),
          body,
          headers: { "If-Match": `"${of.version}"` },
        })
      ).data,
    onSuccess: (detail) => changed(client, detail),
    // 다른 창에서 먼저 고쳤으면 지금 모습을 다시 읽어요.
    onError: (_error, { of }) =>
      void client.invalidateQueries({ queryKey: dealKey(of.request_id) }),
  });
}

/** 의뢰에 하는 한 가지: 답하기, 아직 찾는다고 알리기, 그만두기, 다시 동의하기. */
export type DealAct =
  | { readonly do: "answer"; readonly listing_id: string; readonly answer: DealAnswer }
  | { readonly do: "entrust"; readonly listing_id: string; readonly notice_version: number }
  | { readonly do: "still" }
  | { readonly do: "end" }
  | { readonly do: "agree"; readonly notice_version: number };

export function useDealAct(id: string) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: async (act: DealAct): Promise<DealRequestDetail> => {
      switch (act.do) {
        case "answer": {
          const { listing_id, answer } = act;
          return (await answerDealListing({ ...at(id), body: { listing_id, answer } })).data;
        }
        case "entrust": {
          const { listing_id, notice_version } = act;
          const body = { listing_id, answer: "broker", notice_version } as const;
          return (await answerDealListing({ ...at(id), body })).data;
        }
        case "still":
          return (await stillLooking(at(id))).data;
        case "end":
          return (await endDealRequest(at(id))).data;
        case "agree":
          return (
            await agreeToDealBrokerage({
              ...at(id),
              body: { notice_version: act.notice_version },
            })
          ).data;
      }
    },
    onSuccess: (detail) => changed(client, detail),
    // 그사이 끝났거나 볼 수 없게 된 매물이면 지금 모습을 다시 읽어요.
    onError: () => void client.invalidateQueries({ queryKey: dealKey(id) }),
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
