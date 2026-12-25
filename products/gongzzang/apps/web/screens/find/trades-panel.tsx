/** @jsxImportSource @perfectory/ui */
"use client";

import { Panel, PanelSection, Stack, Text } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { Quiet } from "@/features/parcel/fact";
import { realTransaction } from "@/features/parcel/facts/real-transaction";
import {
  Coverage,
  NearDeals,
  OwnDeals,
  useMedianWords,
} from "@/features/parcel/facts/real-transaction/deals";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";

/** 이 땅의 실거래와, 같은 동의 공장·창고 실거래 모두. */
export default function TradesPanel({ id: pnu }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("find.trades");
  const tDeals = useTranslations("parcel.realTransaction");
  const median = useMedianWords();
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
  const middle = median(data);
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
          <Coverage data={data} />
        </Stack>
      </PanelSection>
      {data.comparables.length > 0 && (
        <PanelSection title={t("near")}>
          <Stack gap="16">
            {middle && (
              <Text as="p" typography="body-small" strong>
                {middle}
              </Text>
            )}
            <NearDeals data={data} />
            <Quiet>{tDeals("comparablesNote", { from: data.comparables_from.slice(0, 7) })}</Quiet>
          </Stack>
        </PanelSection>
      )}
      <PanelSection>
        <Quiet>{t("notice")}</Quiet>
      </PanelSection>
    </Panel>
  );
}
