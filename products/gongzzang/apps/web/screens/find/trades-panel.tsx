/** @jsxImportSource @perfectory/ui */
"use client";

import { Panel, PanelSection, Skeleton, Stack, Text } from "@perfectory/ui";
import { isWaiting, Read, useRead } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { Quiet } from "@/features/parcel/fact";
import { realTransaction } from "@/features/parcel/facts/real-transaction";
import { MaybeDeals, OwnDeals } from "@/features/parcel/facts/real-transaction/deals";
import {
  type RealTransaction,
  splitDeals,
} from "@/features/parcel/facts/real-transaction/real-transaction";
import { type ParcelDocument, parcelQuery } from "@/lib/api/parcels";
import { useAside } from "@/lib/aside";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { foundAt, type OfParcel } from "@/lib/parcels/place";
import { ReadPanel } from "../frame/read-panel";
import { firstKind, landUseOf, ownPrices } from "./land-facts";
import { TownChart, TownDealsOf, TownPicks, useTown } from "./town-deals";

/** 이 땅의 실거래와, 같은 동의 실거래 모두. */
export default function TradesPanel({ id: pnu, place }: OfParcel): React.ReactElement {
  const t = useTranslations("find.trades");
  const way = usePanelWay();
  const read = foundAt(useRead(realTransaction.query(pnu)), place);
  const parcel = useRead(parcelQuery(pnu));
  const land = useAside(parcel, "land");
  // 먼저 보일 종류를 땅의 지목과 용도지역으로 골라요.
  const known = read.flatMap((data) => (isWaiting(parcel) ? Read.waiting : Read.of(data)));
  return (
    <ReadPanel
      title={t("title")}
      way={way}
      read={known}
      none={{ title: t("none"), what: t("noneWhat") }}
    >
      {(data) => (
        <Panel title={t("title")} {...way}>
          <Trades pnu={pnu} data={data} land={land} />
        </Panel>
      )}
    </ReadPanel>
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
          {isWaiting(town.read) && <Skeleton size="block" />}
          <TownChart town={town} own={ownPrices(data, land)} />
        </Stack>
      </PanelSection>
      <PanelSection title={here("dealsHere", counted)}>
        <Stack gap="16">
          {own.length > 0 ? (
            <OwnDeals pnu={pnu} data={data} town={town.data} />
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
