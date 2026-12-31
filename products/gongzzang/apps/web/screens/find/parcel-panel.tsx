/** @jsxImportSource @perfectory/ui */
"use client";

import { formatAreaM2 } from "@perfectory/korean";
import {
  InfoList,
  Panel,
  PanelName,
  PanelSection,
  Skeleton,
  Stack,
  Text,
  TextButton,
  toast,
} from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import type { Parcel } from "@/features/parcel/fact";
import { courtAuction } from "@/features/parcel/facts/court-auction";
import { listings } from "@/features/parcel/facts/listings";
import { ListingRows } from "@/features/parcel/facts/listings/rows";
import { publicAuction } from "@/features/parcel/facts/public-auction";
import { realTransaction } from "@/features/parcel/facts/real-transaction";
import { complexQuery } from "@/lib/api/complexes";
import { mainZoning, type ParcelDocument, parcelQuery } from "@/lib/api/parcels";
import { useAddresses } from "@/lib/api/use-addresses";
import findWords from "@/lib/i18n/messages/find.ko.json";
import findLandWords from "@/lib/i18n/messages/find-land.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import type { OfParcel } from "@/lib/parcels/place";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { Deals, Folds, Lost, useFolded } from "./land-facts";
import { lotOf } from "./listing-card";
import { Sales } from "./sale-rows";
import { ShareButton } from "./share";

const useTranslations = translationsFrom(findWords, findLandWords);

const won = new Intl.NumberFormat("ko-KR", { notation: "compact", maximumFractionDigits: 1 });

/** 땅 하나: 여기 나온 매물, 경매와 공매, 실거래, 그리고 공공 기록에 적힌 땅과 건물. */
export default function ParcelPanel({ id: pnu, place }: OfParcel): React.ReactElement {
  const t = useTranslations("find.parcel");
  const way = usePanelWay();
  const read = useQuery(parcelQuery(pnu));
  const [here, court, onbid, deals] = [
    useQuery(listings.query(pnu)),
    useQuery(courtAuction.query(pnu)),
    useQuery(publicAuction.query(pnu)),
    useQuery(realTransaction.query(pnu)),
  ];
  const folded = useFolded(pnu);
  const [address = ""] = useAddresses([place?.current_code ?? pnu]);
  if (!read.data)
    return (
      <WaitingPanel
        title={t("title")}
        way={way}
        read={waitOn(read, place === undefined)}
        none={{ title: t("none"), what: t("noneWhat") }}
      />
    );
  const parcel: Parcel = { pnu, data: read.data, place };
  return (
    <Panel title={t("title")} actions={<ShareButton />} {...way}>
      <PanelSection>
        <Head address={address} data={read.data} complex={place?.enclosing_complex_id} />
      </PanelSection>
      <Lost
        reads={[
          { fact: listings, read: here },
          { fact: courtAuction, read: court },
          { fact: publicAuction, read: onbid },
          { fact: realTransaction, read: deals },
          ...folded,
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
      <Deals pnu={pnu} read={deals.data} land={read.data} />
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
          <CopyNumber pnu={place?.current_code ?? pnu} />
          <Text as="p" typography="caption" color="tertiary">
            {t("notice")}
          </Text>
        </Stack>
      </PanelSection>
    </Panel>
  );
}

function Head({
  address,
  data,
  complex,
}: {
  readonly address: string;
  readonly data: ParcelDocument;
  readonly complex: string | null | undefined;
}) {
  const t = useTranslations("find.parcel");
  const { push } = usePanelStack();
  const around = useQuery({ ...complexQuery(complex ?? ""), enabled: Boolean(complex) }).data;
  const lot = lotOf(address);
  const region = address.slice(0, -lot.length).trim();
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
        <PanelName>{lot}</PanelName>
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
