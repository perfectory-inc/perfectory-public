/** @jsxImportSource @perfectory/ui */
"use client";

import { Accordion, Button, PanelSection, Skeleton, Stack, Text } from "@perfectory/ui";
import { isWaiting, Read, useExtras, useReads } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { FOLDS, type Parcel, type ParcelFact } from "@/features/parcel/fact";
import { FACTS } from "@/features/parcel/facts";
import { MaybeDeals, OwnDeals } from "@/features/parcel/facts/real-transaction/deals";
import {
  INDUSTRIAL_LAND,
  kindOf,
  type RealTransaction,
  splitDeals,
} from "@/features/parcel/facts/real-transaction/real-transaction";
import { useFloorArea } from "@/features/parcel/site";
import { mainZoning, type ParcelDocument } from "@/lib/api/parcels";
import { useAside } from "@/lib/aside";
import { wordOf } from "@/lib/i18n/word-of";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import type { DealKind } from "@/lib/search/data-api";
import type { OwnPrices } from "./deals-chart";
import { TownChart, TownDealsOf, useTown } from "./town-deals";

/** 공공 기록이 땅 하나를 두고 말하는 것. 필지 판과, 그 땅에 나온 매물의 판이 같이 보여요. */

const FOLDED = FACTS.filter((fact) => fact.fold);
const NAMES = FOLDED.map(({ text }) => text.name);
/** 판에서 바로 보이는 실거래. */
const DEALS = 3;

type FactRead = { readonly fact: ParcelFact; readonly read: Read<unknown> };

/** 접힌 줄들이 읽는 것 모두, 무엇을 읽은 것인지와 함께. 못 읽은 것은 판이 그 이름을 말해요. */
export function useFolded(pnu: string): FactRead[] {
  const reads = useReads(FOLDED.map((fact) => fact.query(pnu)));
  useExtras(reads, NAMES);
  return FOLDED.map((fact, at) => ({ fact, read: reads[at] ?? Read.waiting }));
}

const unread = () => undefined;

/** 그래프에 놓을 이 땅의 것. 이 땅의 거래로 정해진 것만 점으로 찍어요. */
export const ownPrices = (
  read: RealTransaction | null | undefined,
  land: ParcelDocument | null | undefined,
): OwnPrices => ({ deals: read ? splitDeals(read).own : [], official: land?.price });

const soldAs = (read: RealTransaction) =>
  splitDeals(read).own.flatMap((deal) => kindOf(deal) ?? [])[0];

/** 이 땅의 동에서 먼저 보일 거래: 이 땅에서 마지막에 팔린 것과 같은 종류, 없으면 지목을 따라 공장이나 토지. */
export function firstKind(
  read: RealTransaction | null | undefined,
  land: ParcelDocument | null | undefined,
): DealKind {
  const industrial = INDUSTRIAL_LAND.has(land?.characteristics?.land_category ?? "");
  return (read && soldAs(read)) ?? (industrial ? "factory" : "land");
}

/** 필지에 적힌 용도지역의 이름. */
export const landUseOf = (land: ParcelDocument | null | undefined): string | undefined =>
  (land && mainZoning(land))?.zone_name ?? undefined;

type DealsProps = {
  /** 판의 위에 붙은 탭이 찾아오는 이름. */
  readonly id?: string;
  readonly pnu: string;
  readonly read: RealTransaction | null;
  readonly land: ParcelDocument | null;
};

/** 이 땅의 거래가 먼저이고, 없으면 같은 동의 거래예요. 땅과 그 거래를 다 읽어야 무엇을 먼저 보일지 알아요. */
export function Deals({
  read,
  land,
  ...of
}: Pick<DealsProps, "id" | "pnu"> & {
  readonly [Of in "read" | "land"]: DealsProps[Of] | undefined;
}) {
  if (read === undefined || land === undefined) return null;
  return read && splitDeals(read).own.length > 0 ? (
    <OwnFirst {...of} read={read} land={land} />
  ) : (
    <TownOnly {...of} read={read} land={land} />
  );
}

function TownOnly({ id, pnu, read, land }: DealsProps) {
  const town = useTown({ pnu }, firstKind(read, land), { landUse: landUseOf(land) });
  return (
    <>
      <TownDealsOf id={id} town={town} own={ownPrices(read, land)} />
      {read && splitDeals(read).maybe.length > 0 && (
        <PanelSection>
          <MaybeDeals data={read} />
        </PanelSection>
      )}
    </>
  );
}

function OwnFirst({ id, pnu, read, land }: DealsProps & { readonly read: RealTransaction }) {
  const t = useTranslations("find.parcel");
  const { push } = usePanelStack();
  // 집이나 전월세만 있는 땅은 견줄 것이 없어요.
  const kind = soldAs(read);
  const town = useTown({ pnu }, kind ?? "land", {
    landUse: landUseOf(land),
    asks: kind !== undefined,
  });
  const around = useAside(town.read, "townDeals");
  return (
    <PanelSection
      {...(id && { id })}
      title={t("deals")}
      side={
        <Text typography="caption" color="tertiary">
          {t("dealsHere", splitDeals(read).counted)}
        </Text>
      }
    >
      <Stack gap="16">
        {town.zone !== "all" && <TownChart town={town} own={ownPrices(read, land)} />}
        <OwnDeals pnu={pnu} data={read} only={DEALS} town={around} />
        <MaybeDeals data={read} />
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
  // 못 읽었으면 이것을 셈하는 건물의 두 기록이 그렇다고 말해요.
  const floorArea = useFloorArea([parcel.pnu]).match({
    waiting: unread,
    lost: unread,
    read: (area) => area,
  });
  const items = FOLDS.flatMap((id) => {
    const here = reads.filter(({ fact }) => fact.fold?.under === id);
    const title = t(`fold.${id}`);
    if (here.some(({ read }) => isWaiting(read))) {
      return [{ id: `${id}-waiting`, title, summary: t("reading"), children: <Skeleton /> }];
    }
    const said = here.flatMap(({ fact, read }) => {
      const say = fact.fold?.say(
        read.match({ waiting: unread, lost: unread, read: (answer) => answer }),
        { ...parcel, floorArea },
        (key, values) => wordOf(words, `${fact.id}.${key}`, values) ?? "",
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
