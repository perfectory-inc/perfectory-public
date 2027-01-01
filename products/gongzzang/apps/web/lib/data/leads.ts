"use client";

import { proposeListing } from "@perfectory/platform/listing";
import {
  activityAreas,
  type DealConditions,
  type DealLead,
  dealLeads,
  notifications,
  readNotification,
  setActivityAreas,
} from "@perfectory/platform/member";
import { shownIn } from "@perfectory/ui/send";
import { infiniteQueryOptions, queryOptions, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";
import type { ListingView } from "@/lib/listings/platform";
import { type Telling, useSend } from "@/lib/send";
import { notificationsRead } from "./notifications";

const leadsKey = (office: string) => ["deal-leads", office] as const;
const areasKey = (office: string) => ["activity-areas", office] as const;

/** 사무소가 받은 매수 의뢰, 새것부터 한 쪽씩. */
export const leadsQuery = (office: string) =>
  infiniteQueryOptions({
    queryKey: leadsKey(office),
    queryFn: async ({ pageParam, signal }) =>
      (
        await dealLeads({
          signal,
          path: { organization_id: office },
          query: pageParam ? { page_token: pageParam } : {},
        })
      ).data,
    initialPageParam: null as string | null,
    getNextPageParam: (page) => page.next_page_token,
    refetchOnWindowFocus: true,
  });

/** 의뢰를 열면 그 의뢰의 알림을 읽은 것이 돼요: 「새 의뢰」는 읽지 않은 알림이에요. */
export function useSeeLead(office: string, { lead_id, new: fresh }: DealLead): void {
  const client = useQueryClient();
  useEffect(() => {
    if (!fresh) return;
    const see = async () => {
      const { data } = await notifications({ query: { unread_only: true, limit: 100 } });
      const of = data.filter(({ target_id }) => target_id === lead_id);
      await Promise.all(
        of.map(({ notification_id }) => readNotification({ path: { notification_id } })),
      );
      if (of.length === 0) return;
      await notificationsRead(client);
      await client.invalidateQueries({ queryKey: leadsKey(office) });
    };
    // 다음에 열 때 다시 읽어요.
    see().catch(() => {});
  }, [client, office, lead_id, fresh]);
}

/** 우리 매물을 그 의뢰에 제안해요. 그 매물의 공동중개 동의도 함께 켜져요. */
export function usePropose(office: string, telling: Telling) {
  const client = useQueryClient();
  return useSend({
    send: async ({ lead_id, listing_id }: { lead_id: string; listing_id: string }, headers) => {
      await proposeListing({ path: { listing_id }, body: { lead_id }, headers });
    },
    shows: "after",
    reread: () => client.invalidateQueries({ queryKey: leadsKey(office) }),
    ...telling,
  });
}

const within = (value: number | null, min?: number | null, max?: number | null): boolean =>
  (min == null && max == null) ||
  (value !== null && (min == null || value >= min) && (max == null || value <= max));

/** 찾는 조건에 모두 맞는 매매 매물인가. 면적을 모르면 맞는다고 하지 않아요. */
export function fits({ listing, area }: ListingView, of: DealConditions): boolean {
  const { category } = listing;
  const { regions = [], categories = [] } = of;
  return (
    (regions.length === 0 ||
      regions.some((code) => listing.parcels[0]?.pnu.startsWith(code) ?? false)) &&
    (categories.length === 0 || categories.some((each) => each === category)) &&
    within(listing.sale_price_krw ?? null, of.price_min_krw, of.price_max_krw) &&
    within(area.land_m2 ?? null, of.land_area_min_m2, of.land_area_max_m2) &&
    within(area.floor_m2 ?? null, of.building_area_min_m2, of.building_area_max_m2)
  );
}

/** 사무소가 의뢰를 받을 지역들. */
export const activityAreasQuery = (office: string) =>
  queryOptions({
    queryKey: areasKey(office),
    queryFn: async ({ signal }) =>
      (await activityAreas({ signal, path: { organization_id: office } })).data,
  });

/** 의뢰를 받을 지역을 통째로 다시 적어요. */
export function useSetAreas(office: string, telling: Telling) {
  const client = useQueryClient();
  const { queryKey } = activityAreasQuery(office);
  return useSend({
    send: async (areas: string[]) =>
      (
        await setActivityAreas({
          path: { organization_id: office },
          body: { areas },
          // 이어서 누른 것은 앞의 것이 저장된 판 위에 적어요.
          headers: { "If-Match": `"${client.getQueryData(queryKey)?.version}"` },
        })
      ).data,
    shows: (areas) => [shownIn(queryKey, (now) => ({ ...now, areas }))],
    done: (now) => {
      client.setQueryData(queryKey, now);
      void client.invalidateQueries({ queryKey: leadsKey(office) });
    },
    ...telling,
  });
}
