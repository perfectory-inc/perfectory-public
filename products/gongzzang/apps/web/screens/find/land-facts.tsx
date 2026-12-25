/** @jsxImportSource @perfectory/ui */
"use client";

import { Accordion, Alert, Button, PanelSection, Skeleton, Stack, Text } from "@perfectory/ui";
import { useQueries } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { FOLDS, type Parcel, type ParcelFact } from "@/features/parcel/fact";
import { FACTS } from "@/features/parcel/facts";
import { MaybeDeals, OwnDeals } from "@/features/parcel/facts/real-transaction/deals";
import {
  INDUSTRIAL_LAND,
  isFactorySale,
  type RealTransaction,
  splitDeals,
} from "@/features/parcel/facts/real-transaction/real-transaction";
import type { ParcelDocument } from "@/lib/api/parcels";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { DealsChart, type OwnPrices } from "./deals-chart";
import { FactoryDealsOf, useFactoryDeals } from "./factory-deals";

/** 공공 기록이 땅 하나를 두고 말하는 것. 필지 판과, 그 땅에 나온 매물의 판이 같이 보여요. */

const FOLDED = FACTS.filter((fact) => fact.fold);
/** 판에서 바로 보이는 실거래. */
const DEALS = 3;

type Read = ReturnType<typeof useQueries<ReturnType<ParcelFact["query"]>[]>>[number];
type FactRead = { readonly fact: ParcelFact; readonly read: Read };

/** 접힌 줄들이 읽는 것 모두, 무엇을 읽은 것인지와 함께. */
export function useFolded(pnu: string): FactRead[] {
  const reads = useQueries({ queries: FOLDED.map((fact) => fact.query(pnu)) });
  return FOLDED.map((fact, at) => ({ fact, read: reads[at] as Read }));
}

/** 읽지 못한 것들의 이름. 말없이 빠지면 이 땅에 없는 것으로 읽혀요. */
export function Lost({
  reads,
}: {
  readonly reads: readonly {
    readonly fact: Pick<ParcelFact, "text">;
    readonly read: Pick<Read, "isError" | "data" | "refetch">;
  }[];
}) {
  const t = useTranslations("find.parcel");
  const lost = reads.filter(({ read }) => read.isError && read.data === undefined);
  if (lost.length === 0) return null;
  const again = () => {
    for (const { read } of lost) void read.refetch();
  };
  return (
    <PanelSection>
      <Stack gap="12">
        <Alert color="red" icon="warning" title={t("lost")}>
          {lost.map(({ fact }) => fact.text.name).join(" · ")}
        </Alert>
        <Button block size="s" color="neutral" variant="weak" onPress={again}>
          {t("again")}
        </Button>
      </Stack>
    </PanelSection>
  );
}

/** 무엇의 실거래를 보일지. 이 땅의 거래를 아직 못 읽었거나 보일 것이 없으면 없어요. */
export function dealsOf(
  read: RealTransaction | null | undefined,
  land: ParcelDocument | null | undefined,
): "own" | "town" | "maybe" | undefined {
  if (read === undefined) return undefined;
  const deals = read && splitDeals(read);
  if (deals?.own.length) return "own";
  if (INDUSTRIAL_LAND.has(land?.characteristics?.land_category ?? "")) return "town";
  return deals?.maybe.length ? "maybe" : undefined;
}

/** 그래프에 놓을 이 땅의 것. 이 땅의 거래로 정해진 것만 점으로 찍어요. */
export const ownPrices = (
  read: RealTransaction | null | undefined,
  land: ParcelDocument | null | undefined,
): OwnPrices => ({
  deals: read ? splitDeals(read).own.filter(isFactorySale) : [],
  official: land?.price,
});

/** 이 땅의 거래가 먼저이고, 없으면 같은 동의 공장·창고 거래예요. */
export function Deals({
  id,
  pnu,
  read,
  land,
}: {
  /** 판의 위에 붙은 탭이 찾아오는 이름. */
  readonly id?: string;
  readonly pnu: string;
  readonly read: RealTransaction | null | undefined;
  readonly land: ParcelDocument | null | undefined;
}) {
  const t = useTranslations("find.parcel");
  const { push } = usePanelStack();
  const of = dealsOf(read, land);
  const own = ownPrices(read, land);
  // 공장이나 창고를 판 적이 있는 땅만 동의 공장과 견줘요.
  const { data: town } = useFactoryDeals({ pnu }, of === "own" && own.deals.length > 0);
  const deals = read && splitDeals(read);
  const maybe = read && <MaybeDeals data={read} />;
  if (of === "town") {
    return (
      <>
        <FactoryDealsOf id={id} where={{ pnu }} own={own} />
        {deals && deals.maybe.length > 0 && <PanelSection>{maybe}</PanelSection>}
      </>
    );
  }
  if (!of || !read || !deals) return null;
  if (of === "maybe") {
    return (
      <PanelSection {...(id && { id })} title={t("deals")}>
        {maybe}
      </PanelSection>
    );
  }
  return (
    <PanelSection
      {...(id && { id })}
      title={t("deals")}
      side={
        <Text typography="caption" color="tertiary">
          {t("dealsHere", { count: deals.count, cancelled: deals.cancelled })}
        </Text>
      }
    >
      <Stack gap="16">
        {town && <DealsChart town={town} own={own} />}
        <OwnDeals data={read} only={DEALS} town={town} />
        {maybe}
        <Button
          block
          color="neutral"
          variant="weak"
          onPress={() => push({ kind: "parcel", id: pnu, view: "trades" })}
        >
          {t("allDeals")}
        </Button>
      </Stack>
    </PanelSection>
  );
}

/** 접힌 줄 일곱. 줄에 모인 것을 다 읽어야 요점을 말하니, 그때까지는 자리만 보여요. */
export function Folds({
  parcel,
  reads,
  shut = false,
}: {
  readonly parcel: Parcel;
  readonly reads: readonly FactRead[];
  /** 처음에는 모두 접어 둬요. */
  readonly shut?: boolean;
}) {
  const t = useTranslations("find.parcel");
  const words = useTranslations("parcel");
  const items = FOLDS.flatMap((id) => {
    const here = reads.filter(({ fact }) => fact.fold?.under === id);
    const title = t(`fold.${id}`);
    if (here.some(({ read }) => read.isPending)) {
      return [{ id: `${id}-waiting`, title, summary: t("reading"), children: <Skeleton /> }];
    }
    const said = here.flatMap(({ fact, read }) => {
      const say = fact.fold?.say(read.data, parcel, (key, values) =>
        words(`${fact.id}.${key}`, values),
      );
      return say ? [{ id: fact.id, ...say }] : [];
    });
    if (said.length === 0) return [];
    return [
      {
        id,
        title,
        summary: said.flatMap(({ summary }) => summary || []).join(" · ") || t("look"),
        open: !shut && said.some(({ open }) => open),
        children: (
          <Stack gap="24">
            {said.map((one) => (
              <div key={one.id}>{one.content}</div>
            ))}
          </Stack>
        ),
      },
    ];
  });
  return <Accordion items={items} />;
}
