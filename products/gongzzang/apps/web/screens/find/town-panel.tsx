/** @jsxImportSource @perfectory/ui */
"use client";

import { Panel, PanelSection, Skeleton, Stack, Text } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Quiet } from "@/features/parcel/fact";
import { dayLabel } from "@/features/parcel/provider-values";
import { priceOfRegion } from "@/lib/deals/on-map";
import { townsOf } from "@/lib/deals/per-area";
import { regionsQuery } from "@/lib/deals/use-deals-on-map";
import findDealsWords from "@/lib/i18n/messages/find-deals.ko.json";
import findTownWords from "@/lib/i18n/messages/find-town.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import type { DealRegions } from "@/lib/search/data-api";
import { useMapStore } from "@/stores/map";
import { TownChart, TownDealsOf, TownPicks, useTown } from "./town-deals";

const useTranslations = translationsFrom(findDealsWords, findTownWords);

/** 지도에서 누른 동 하나의 실거래 모두: 땅마다 찍지 못한 거래까지. */
export default function TownPanel({ id }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("find.town");
  const named = useTranslations("find.zones");
  // 지도에 켜 둔 종류부터 보여요.
  const [first] = useState(() => useMapStore.getState().layers.deals.kinds[0] ?? "factory");
  // 지도에 적힌 값과 같은 용도지역으로 열어요. 지도나 아래의 물음이 받아 둔 답을 볼 뿐, 따로 묻지 않아요.
  const land = useQuery({ ...regionsQuery("land", "legal_dong"), enabled: false }).data;
  const zone = land?.regions.find(({ code }) => code === id)?.zone;
  const town = useTown({ dong: id }, first, { zone });
  const lastYear = useQuery(regionsQuery(town.kind, "legal_dong")).data;
  const here = lastYear?.regions.find(({ code }) => code === id);
  const middle = here && priceOfRegion(town.kind, here);
  // 다른 용도지역을 고르면 그 위에 이 값이 서 있을 수 없어요.
  const price = middle?.zone && middle.zone !== town.zone ? undefined : middle;
  const name = town.data && townsOf(town.data).names[0];
  return (
    <Panel title={name ? t("titleOf", { name }) : t("title")} {...usePanelWay()}>
      <PanelSection>
        <Stack gap="24">
          <TownPicks town={town} />
          {here && price && (
            <Stack gap="4">
              <Text as="p" typography="body-small" color="secondary">
                {price.zone
                  ? t("perZone", { zone: named(price.zone) })
                  : t("per", { sold: price.sold })}
              </Text>
              <Text typography="headline">{t("price", { price: price.value })}</Text>
              {price.byBuilding && (
                <Text as="p" typography="body-small" color="secondary">
                  {t("byBuilding", price.byBuilding)}
                </Text>
              )}
              <Quiet>
                {t("used", {
                  count: price.count,
                  left: here.deal_count - price.count,
                  sold: price.zone ? "zone" : price.sold,
                })}
              </Quiet>
            </Stack>
          )}
          {lastYear && here && <Counts of={lastYear} here={here} />}
          {town.read.isPending ? (
            <Skeleton size="block" />
          ) : (
            <TownChart town={town} own={undefined} small={price !== undefined} />
          )}
        </Stack>
      </PanelSection>
      <TownDealsOf town={town} picked />
    </Panel>
  );
}

/** 최근 1년의 거래가 몇 건이고, 그 가운데 몇 건을 지도에 찍었는지. */
function Counts({
  of: { from, to },
  here,
}: {
  readonly of: DealRegions;
  readonly here: DealRegions["regions"][number];
}) {
  const t = useTranslations("find.town");
  const unknown = here.deal_count - here.placed_deal_count;
  return (
    <Stack gap="4">
      <Text as="p" typography="body" strong>
        {t("lastYear", { count: here.deal_count })}
      </Text>
      {from && to && <Quiet>{t("days", { from: dayLabel(from), to: dayLabel(to) })}</Quiet>}
      {here.placed_deal_count > 0 && (
        <Quiet>{t("placed", { count: here.placed_deal_count })}</Quiet>
      )}
      {unknown > 0 && (
        <>
          <Text as="p" typography="body-small" strong>
            {t("unknown", { count: unknown })}
          </Text>
          <Quiet>{t("why")}</Quiet>
        </>
      )}
    </Stack>
  );
}
