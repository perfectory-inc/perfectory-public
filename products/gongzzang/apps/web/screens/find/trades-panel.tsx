/** @jsxImportSource @perfectory/ui */
"use client";

import { Panel, PanelSection, Skeleton, Stack, Text } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { Quiet } from "@/features/parcel/fact";
import { realTransaction } from "@/features/parcel/facts/real-transaction";
import { MaybeDeals, OwnDeals } from "@/features/parcel/facts/real-transaction/deals";
import {
  type RealTransaction,
  splitDeals,
} from "@/features/parcel/facts/real-transaction/real-transaction";
import { type ParcelDocument, parcelQuery } from "@/lib/api/parcels";
import findDealsWords from "@/lib/i18n/messages/find-deals.ko.json";
import findLandWords from "@/lib/i18n/messages/find-land.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import type { OfParcel } from "@/lib/parcels/place";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { firstKind, landUseOf, ownPrices } from "./land-facts";
import { TownChart, TownDealsOf, TownPicks, useTown } from "./town-deals";

const useTranslations = translationsFrom(findDealsWords, findLandWords);

/** 이 땅의 실거래와, 같은 동의 실거래 모두. */
export default function TradesPanel({ id: pnu, place }: OfParcel): React.ReactElement {
  const t = useTranslations("find.trades");
  const way = usePanelWay();
  const read = useQuery(realTransaction.query(pnu));
  const land = useQuery(parcelQuery(pnu));
  if (!read.data || land.isPending) {
    return (
      <WaitingPanel
        title={t("title")}
        way={way}
        read={waitOn(read.data ? land : read, place === undefined)}
        none={{ title: t("none"), what: t("noneWhat") }}
      />
    );
  }
  return (
    <Panel title={t("title")} {...way}>
      <Trades pnu={pnu} data={read.data} land={land.data} />
    </Panel>
  );
}

/** 위에서 고른 종류가 그래프와, 맨 아래 동의 거래를 같이 바꿔요. */
function Trades({
  pnu,
  data,
  land,
}: {
  readonly pnu: string;
  readonly data: RealTransaction;
  readonly land: ParcelDocument | null | undefined;
}) {
  const t = useTranslations("find.trades");
  const town = useTown({ pnu }, firstKind(data, land), { landUse: landUseOf(land) });
  const here = useTranslations("find.parcel");
  const { own, counted } = splitDeals(data);
  return (
    <>
      <PanelSection>
        <Stack gap="24">
          <TownPicks town={town} />
          {town.read.isPending && <Skeleton size="block" />}
          <TownChart town={town} own={ownPrices(data, land)} />
        </Stack>
      </PanelSection>
      <PanelSection title={here("dealsHere", counted)}>
        <Stack gap="16">
          {own.length > 0 ? (
            <OwnDeals data={data} town={town.data} />
          ) : (
            <Text as="p" typography="body-small" color="tertiary">
              {t("none")}
            </Text>
          )}
          <MaybeDeals data={data} />
        </Stack>
      </PanelSection>
      <TownDealsOf town={town} picked />
      <PanelSection>
        <Quiet>{t("notice")}</Quiet>
      </PanelSection>
    </>
  );
}
