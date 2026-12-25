/** @jsxImportSource @perfectory/ui */
"use client";

import {
  Accordion,
  Alert,
  Button,
  InfoList,
  Panel,
  PanelSection,
  Skeleton,
  Stack,
  Text,
  TextButton,
  toast,
} from "@perfectory/ui";
import { useQueries, useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { parcelPlaceQuery } from "@/features/parcel";
import { FOLDS, type Parcel, type ParcelFact } from "@/features/parcel/fact";
import { FACTS } from "@/features/parcel/facts";
import { courtAuction } from "@/features/parcel/facts/court-auction";
import { listings } from "@/features/parcel/facts/listings";
import { ListingRows } from "@/features/parcel/facts/listings/rows";
import { publicAuction } from "@/features/parcel/facts/public-auction";
import { realTransaction } from "@/features/parcel/facts/real-transaction";
import { NearDeals, OwnDeals } from "@/features/parcel/facts/real-transaction/deals";
import type { RealTransaction } from "@/features/parcel/facts/real-transaction/real-transaction";
import { complexQuery } from "@/lib/api/complexes";
import { jibunOf, mainZoning, type ParcelDocument, parcelQuery } from "@/lib/api/parcels";
import { formatAreaM2 } from "@/lib/listings/format";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { Sales } from "./sale-rows";
import { ShareButton } from "./share";

const FOLDED = FACTS.filter((fact) => fact.fold);
const APART = [listings, courtAuction, publicAuction, realTransaction] as const;
/** 필지 판에서 바로 보이는 실거래. */
const DEALS = 3;
const won = new Intl.NumberFormat("ko-KR", { notation: "compact", maximumFractionDigits: 1 });

/** 땅 하나: 여기 나온 매물, 경매와 공매, 실거래, 그리고 공공 기록에 적힌 땅과 건물. */
export default function ParcelPanel({ id: pnu }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("find.parcel");
  const way = usePanelWay();
  const read = useQuery(parcelQuery(pnu));
  const place = useQuery(parcelPlaceQuery(pnu)).data;
  const [here, court, onbid, deals] = [
    useQuery(listings.query(pnu)),
    useQuery(courtAuction.query(pnu)),
    useQuery(publicAuction.query(pnu)),
    useQuery(realTransaction.query(pnu)),
  ];
  const folded = useQueries({ queries: FOLDED.map((fact) => fact.query(pnu)) });
  if (!read.data)
    return (
      <WaitingPanel
        title={t("title")}
        way={way}
        read={waitOn(read)}
        none={{ title: t("none"), what: t("noneWhat") }}
      />
    );
  const parcel: Parcel = { pnu, data: read.data, place };
  return (
    <Panel title={t("title")} actions={<ShareButton />} {...way}>
      <PanelSection>
        <Head pnu={pnu} data={read.data} complex={place?.enclosing_complex_id} />
      </PanelSection>
      <Lost
        reads={[
          ...APART.map((fact, at) => ({ fact, read: [here, court, onbid, deals][at] })),
          ...FOLDED.map((fact, at) => ({ fact, read: folded[at] })),
        ]}
      />
      {!here.isError && (
        <PanelSection
          title={
            here.data?.items.length
              ? t(here.data.next_page_token ? "listingsMore" : "listings", {
                  count: here.data.items.length,
                })
              : t("listingsHere")
          }
        >
          {here.isPending ? (
            <Skeleton size="block" />
          ) : here.data.items.length > 0 ? (
            <ListingRows views={here.data.items} />
          ) : (
            <Text as="p" typography="body-small" color="tertiary">
              {t("noListings")}
            </Text>
          )}
        </PanelSection>
      )}
      <Sales pnu={pnu} court={court.data ?? null} onbid={onbid.data} />
      {deals.data && <Deals pnu={pnu} data={deals.data} />}
      <PanelSection
        title={t("record")}
        side={
          <Text typography="caption" color="tertiary">
            {t("recordSide")}
          </Text>
        }
      >
        <Folds parcel={parcel} reads={folded} />
      </PanelSection>
      <PanelSection>
        <Stack gap="8" align="start">
          <CopyNumber pnu={pnu} />
          <Text as="p" typography="caption" color="tertiary">
            {t("notice")}
          </Text>
        </Stack>
      </PanelSection>
    </Panel>
  );
}

function Head({
  pnu,
  data,
  complex,
}: {
  readonly pnu: string;
  readonly data: ParcelDocument;
  readonly complex: string | null | undefined;
}) {
  const t = useTranslations("find.parcel");
  const jibun = jibunOf(pnu, useTranslations("panels.parcel.summary")("mountain"));
  const { push } = usePanelStack();
  const around = useQuery({ ...complexQuery(complex ?? ""), enabled: Boolean(complex) }).data;
  const { name, lowest_name: lowest } = data.legal_dong ?? {};
  const region = lowest && name?.endsWith(lowest) ? name.slice(0, -lowest.length).trim() : name;
  const area = data.characteristics?.area_m2;
  const price = data.price?.price_per_m2;
  return (
    <Stack gap="16">
      <Stack gap="4" align="start">
        {region && (
          <Text typography="body-small" color="secondary">
            {region}
          </Text>
        )}
        <Text as="h2" typography="title">
          {lowest ? `${lowest} ${jibun}` : jibun}
        </Text>
        {complex && around && (
          <TextButton
            size="body-small"
            onPress={() => push({ kind: "complex", id: complex, view: "summary" })}
          >
            {around.name}
          </TextButton>
        )}
      </Stack>
      <InfoList
        look="cells"
        rows={[
          [t("area"), area == null ? t("unsaid") : formatAreaM2(area)],
          [t("zone"), mainZoning(data)?.zone_name ?? t("unsaid")],
          [t("price"), price == null ? t("unsaid") : t("pricePerM2", { price: won.format(price) })],
        ]}
      />
    </Stack>
  );
}

type Read = ReturnType<typeof useQueries<ReturnType<ParcelFact["query"]>[]>>[number];

/** 읽지 못한 것들의 이름. 말없이 빠지면 이 땅에 없는 것으로 읽혀요. */
function Lost({
  reads,
}: {
  readonly reads: readonly {
    readonly fact: Pick<ParcelFact, "text">;
    readonly read: Pick<Read, "isError" | "data" | "refetch"> | undefined;
  }[];
}) {
  const t = useTranslations("find.parcel");
  const lost = reads.filter(({ read }) => read?.isError && read.data === undefined);
  if (lost.length === 0) return null;
  const again = () => {
    for (const { read } of lost) void read?.refetch();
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

/** 이 땅의 거래가 먼저이고, 없으면 같은 동의 공장·창고 거래예요. */
function Deals({ pnu, data }: { readonly pnu: string; readonly data: RealTransaction }) {
  const t = useTranslations("find.parcel");
  const { push } = usePanelStack();
  const own = data.transactions.length > 0;
  if (!own && data.comparables.length === 0) return null;
  const count = data.transactionTotal + data.comparables.length;
  return (
    <PanelSection
      title={t("deals")}
      side={
        <Text typography="caption" color="tertiary">
          {t(own ? "dealsHere" : "dealsNear")}
        </Text>
      }
    >
      <Stack gap="16">
        {own ? <OwnDeals data={data} only={DEALS} /> : <NearDeals data={data} only={DEALS} />}
        <Button
          block
          color="neutral"
          variant="weak"
          onPress={() => push({ kind: "parcel", id: pnu, view: "trades" })}
        >
          {t("allDeals", { count })}
        </Button>
      </Stack>
    </PanelSection>
  );
}

/** 접힌 줄 일곱. 줄에 모인 것을 다 읽어야 요점을 말하니, 그때까지는 자리만 보여요. */
function Folds({ parcel, reads }: { readonly parcel: Parcel; readonly reads: readonly Read[] }) {
  const t = useTranslations("find.parcel");
  const words = useTranslations("parcel");
  const items = FOLDS.flatMap((id) => {
    const here = FOLDED.map((fact, at) => ({ fact, read: reads[at] })).filter(
      ({ fact }) => fact.fold?.under === id,
    );
    const title = t(`fold.${id}`);
    if (here.some(({ read }) => read?.isPending)) {
      return [{ id: `${id}-waiting`, title, summary: t("reading"), children: <Skeleton /> }];
    }
    const said = here.flatMap(({ fact, read }) => {
      const say = fact.fold?.say(read?.data, parcel, (key, values) =>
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
        open: said.some(({ open }) => open),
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

function CopyNumber({ pnu }: { readonly pnu: string }) {
  const t = useTranslations("find.parcel");
  const copy = () =>
    navigator.clipboard
      .writeText(pnu)
      .then(() => toast(t("copied")))
      .catch(() => toast(t("copyFailed"), { done: false }));
  return (
    <TextButton size="caption" color="neutral" underline onPress={() => void copy()}>
      {t("number", { number: pnu })}
    </TextButton>
  );
}
