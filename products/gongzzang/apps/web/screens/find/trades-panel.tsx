/** @jsxImportSource @perfectory/ui */
"use client";

import { Panel, PanelSection, Skeleton, Stack, Text } from "@perfectory/ui";
import { isWaiting, Read } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { Quiet } from "@/features/parcel/fact";
import { MaybeDeals, OwnDeals } from "@/features/parcel/facts/real-transaction/deals";
import { type Deals, splitDeals } from "@/features/parcel/facts/real-transaction/real-transaction";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { isAnswered, type Parcel, saidOf } from "@/lib/parcels/parcel";
import type { OfParcel } from "@/lib/parcels/use-parcel";
import type { TownDeals } from "@/lib/search/data-api";
import { ReadPanel } from "../frame/read-panel";
import { firstKind, landUseOf, ownPrices } from "./land-facts";
import { TownChart, TownDealsOf, TownPicks, useTown } from "./town-deals";

/** 이 땅의 실거래와, 같은 동의 실거래 모두. */
export default function TradesPanel({ parcel }: OfParcel): React.ReactElement {
  const t = useTranslations("find.trades");
  const way = usePanelWay();
  const deals = saidOf(parcel, "deals");
  return (
    <ReadPanel
      title={t("title")}
      way={way}
      read={Read.of(!deals && isAnswered(parcel, "deals") ? null : parcel)}
      none={{ title: t("none"), what: t("noneWhat") }}
    >
      {() => (
        <Panel title={t("title")} {...way}>
          <Trades parcel={parcel} deals={deals} />
        </Panel>
      )}
    </ReadPanel>
  );
}

/** 위에서 고른 종류가 그래프와, 맨 아래 동의 거래를 같이 바꿔요. */
function Trades({ parcel, deals }: { readonly parcel: Parcel; readonly deals: Deals | undefined }) {
  const t = useTranslations("find.trades");
  const town = useTown({ pnu: parcel.pnu }, firstKind(parcel), { landUse: landUseOf(parcel) });
  return (
    <>
      <PanelSection>
        <Stack gap="24">
          <TownPicks town={town} />
          {isWaiting(town.read) && <Skeleton size="block" />}
          <TownChart town={town} own={ownPrices(parcel)} />
        </Stack>
      </PanelSection>
      {deals && <Here pnu={parcel.pnu} deals={deals} town={town.data} />}
      <TownDealsOf town={town} picked />
      <PanelSection>
        <Quiet>{t("notice")}</Quiet>
      </PanelSection>
    </>
  );
}

/** 이 땅의 거래와, 이 땅의 것일 수도 있는 거래. */
function Here({
  pnu,
  deals,
  town,
}: {
  readonly pnu: string;
  readonly deals: Deals;
  readonly town: TownDeals | undefined;
}) {
  const t = useTranslations("find.trades");
  const here = useTranslations("find.parcel");
  const { own, counted } = splitDeals(deals);
  return (
    <PanelSection title={here("dealsHere", counted)}>
      <Stack gap="16">
        {own.length > 0 ? (
          <OwnDeals pnu={pnu} data={deals} town={town} />
        ) : (
          <Text as="p" typography="body-small" color="tertiary">
            {t("none")}
          </Text>
        )}
        <MaybeDeals data={deals} />
      </Stack>
    </PanelSection>
  );
}
