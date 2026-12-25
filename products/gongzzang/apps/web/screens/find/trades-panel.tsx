/** @jsxImportSource @perfectory/ui */
"use client";

import { Panel, PanelSection, Stack, Text } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { Quiet } from "@/features/parcel/fact";
import { realTransaction } from "@/features/parcel/facts/real-transaction";
import { MaybeDeals, OwnDeals } from "@/features/parcel/facts/real-transaction/deals";
import { splitDeals } from "@/features/parcel/facts/real-transaction/real-transaction";
import { parcelQuery } from "@/lib/api/parcels";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { DealsChart, drawnOf } from "./deals-chart";
import { FactoryDealsOf, useFactoryDeals } from "./factory-deals";
import { ownPrices } from "./land-facts";

/** 이 땅의 실거래와, 같은 동의 공장·창고 실거래 모두. */
export default function TradesPanel({ id: pnu }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("find.trades");
  const way = usePanelWay();
  const read = useQuery(realTransaction.query(pnu));
  const land = useQuery(parcelQuery(pnu)).data;
  const town = useFactoryDeals({ pnu }).data;
  if (!read.data) {
    return (
      <WaitingPanel
        title={t("title")}
        way={way}
        read={waitOn(read)}
        none={{ title: t("none"), what: t("noneWhat") }}
      />
    );
  }
  const { data } = read;
  const deals = splitDeals(data);
  return (
    <Panel title={t("title")} {...way}>
      {town && drawnOf(town).length > 0 && (
        <PanelSection>
          <DealsChart town={town} own={ownPrices(data, land)} />
        </PanelSection>
      )}
      <PanelSection title={t("own", { count: deals.count, cancelled: deals.cancelled })}>
        <Stack gap="16">
          {deals.own.length > 0 ? (
            <OwnDeals data={data} town={town} />
          ) : (
            <Text as="p" typography="body-small" color="tertiary">
              {t("none")}
            </Text>
          )}
          <MaybeDeals data={data} />
        </Stack>
      </PanelSection>
      <FactoryDealsOf where={{ pnu }} chart={false} />
      <PanelSection>
        <Quiet>{t("notice")}</Quiet>
      </PanelSection>
    </Panel>
  );
}
