/** @jsxImportSource @perfectory/ui */
"use client";

import { Accordion, Button, PanelSection, Skeleton, Stack, Text } from "@perfectory/ui";
import { isWaiting, type Read, useExtras, useReads } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { FOLDS, type ParcelFact } from "@/features/parcel/fact";
import { FACTS } from "@/features/parcel/facts";
import { MaybeDeals, OwnDeals } from "@/features/parcel/facts/real-transaction/deals";
import {
  INDUSTRIAL_LAND,
  kindOf,
  type Deals as ParcelDeals,
  splitDeals,
} from "@/features/parcel/facts/real-transaction/real-transaction";
import { useAside } from "@/lib/aside";
import { wordOf } from "@/lib/i18n/word-of";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { nameOf, type Parcel, saidOf } from "@/lib/parcels/parcel";
import type { DealKind } from "@/lib/search/data-api";
import type { OwnPrices } from "./deals-chart";
import { TownChart, TownDealsOf, useTown } from "./town-deals";

/** 공공 기록이 땅 하나를 두고 말하는 것. 필지 판과, 그 땅에 나온 매물의 판이 같이 보여요. */

const FOLDED = FACTS.filter((fact) => fact.fold);
/** 그 가운데 땅의 답에 없어 따로 묻는 것. */
const ASKING = FOLDED.filter((fact) => fact.query);
const NAMES = ASKING.map(({ text }) => text.name);
/** 판에서 바로 보이는 실거래. */
const DEALS = 3;

const unread = () => undefined;

/** 이 땅의 거래로 정해진 것. */
const ownDeals = (parcel: Parcel | null) => {
  const deals = saidOf(parcel, "deals");
  return deals ? splitDeals(deals).own : [];
};

/** 그래프에 놓을 이 땅의 것. 이 땅의 거래로 정해진 것만 점으로 찍어요. */
export const ownPrices = (parcel: Parcel | null): OwnPrices => ({
  deals: ownDeals(parcel),
  official: saidOf(parcel, "official_price"),
});

const soldAs = (parcel: Parcel | null) => ownDeals(parcel).flatMap((deal) => kindOf(deal) ?? [])[0];

/** 이 땅의 동에서 먼저 보일 거래: 이 땅에서 마지막에 팔린 것과 같은 종류, 없으면 지목을 따라 공장이나 토지. */
export function firstKind(parcel: Parcel | null): DealKind {
  const category = saidOf(parcel, "land_register")?.land_category;
  return soldAs(parcel) ?? (INDUSTRIAL_LAND.has(category ?? "") ? "factory" : "land");
}

/** 필지에 적힌 용도지역의 이름. */
export const landUseOf = (parcel: Parcel | null): string | undefined =>
  saidOf(parcel, "land_use_plan")?.main_zone?.zone_name ?? undefined;

type DealsProps = {
  /** 판의 위에 붙은 탭이 찾아오는 이름. */
  readonly id?: string;
  readonly pnu: string;
  /** 자료가 없는 땅이면 null 이고, 같은 동의 것은 그래도 보여요. */
  readonly parcel: Parcel | null;
};

/** 이 땅의 거래가 먼저이고, 없으면 같은 동의 거래예요. */
export function Deals({ parcel, ...of }: DealsProps) {
  const deals = saidOf(parcel, "deals");
  return parcel && deals && splitDeals(deals).own.length > 0 ? (
    <OwnFirst {...of} parcel={parcel} deals={deals} />
  ) : (
    <TownOnly {...of} parcel={parcel} />
  );
}

function TownOnly({ id, pnu, parcel }: DealsProps) {
  const town = useTown({ pnu }, firstKind(parcel), { landUse: landUseOf(parcel) });
  const deals = saidOf(parcel, "deals");
  return (
    <>
      <TownDealsOf id={id} town={town} own={ownPrices(parcel)} />
      {deals && splitDeals(deals).maybe.length > 0 && (
        <PanelSection>
          <MaybeDeals data={deals} />
        </PanelSection>
      )}
    </>
  );
}

function OwnFirst({
  id,
  pnu,
  parcel,
  deals,
}: DealsProps & { readonly parcel: Parcel; readonly deals: ParcelDeals }) {
  const t = useTranslations("find.parcel");
  const { push } = usePanelStack();
  // 집이나 전월세만 있는 땅은 견줄 것이 없어요.
  const kind = soldAs(parcel);
  const town = useTown({ pnu }, kind ?? "land", {
    landUse: landUseOf(parcel),
    asks: kind !== undefined,
  });
  const around = useAside(town.read, "townDeals");
  return (
    <PanelSection
      {...(id && { id })}
      title={t("deals")}
      side={
        <Text typography="caption" color="tertiary">
          {t("dealsHere", splitDeals(deals).counted)}
        </Text>
      }
    >
      <Stack gap="16">
        {town.zone !== "all" && <TownChart town={town} own={ownPrices(parcel)} />}
        <OwnDeals pnu={pnu} data={deals} only={DEALS} town={around} />
        <MaybeDeals data={deals} />
        <Button
          block
          color="neutral"
          variant="weak"
          onPress={() => push({ kind: "parcel", id: nameOf(parcel), view: "trades" })}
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
  shut = false,
}: {
  readonly parcel: Parcel;
  /** 처음에는 모두 접어 둬요. */
  readonly shut?: boolean;
}) {
  const t = useTranslations("find.parcel");
  const words = useTranslations("parcel");
  const reads = useReads(ASKING.flatMap((fact) => fact.query?.(parcel) ?? []));
  // 못 읽은 것은 판이 그 이름을 말해요.
  useExtras(reads, NAMES);
  const readOf = (fact: ParcelFact): Read<unknown> | undefined => reads[ASKING.indexOf(fact)];
  const items = FOLDS.flatMap((id) => {
    const here = FOLDED.filter(({ fold }) => fold?.under === id);
    const title = t(`fold.${id}`);
    if (here.map(readOf).some((read) => read && isWaiting(read))) {
      return [{ id: `${id}-waiting`, title, summary: t("reading"), children: <Skeleton /> }];
    }
    const said = here.flatMap((fact) => {
      const say = fact.fold?.say(
        parcel,
        (key, values) => wordOf(words, `${fact.id}.${key}`, values) ?? "",
        readOf(fact)?.match({ waiting: unread, lost: unread, read: (answer) => answer }),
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
