/** @jsxImportSource @perfectory/ui */
"use client";

import { Panel, PanelSection, Stack, Text } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { Quiet } from "@/features/parcel/fact";
import { realTransaction } from "@/features/parcel/facts/real-transaction";
import { OwnDeals } from "@/features/parcel/facts/real-transaction/deals";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { FactoryDealsOf } from "./factory-deals";

/** 이 땅의 실거래와, 같은 동의 공장·창고 실거래 모두. */
export default function TradesPanel({ id: pnu }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("find.trades");
  const way = usePanelWay();
  const read = useQuery(realTransaction.query(pnu));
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
  return (
    <Panel title={t("title")} {...way}>
      <PanelSection title={t("own", { count: data.transactionTotal })}>
        <Stack gap="16">
          {data.transactions.length > 0 ? (
            <OwnDeals data={data} />
          ) : (
            <Text as="p" typography="body-small" color="tertiary">
              {t("none")}
            </Text>
          )}
        </Stack>
      </PanelSection>
      <FactoryDealsOf where={{ pnu }} />
      <PanelSection>
        <Quiet>{t("notice")}</Quiet>
      </PanelSection>
    </Panel>
  );
}
