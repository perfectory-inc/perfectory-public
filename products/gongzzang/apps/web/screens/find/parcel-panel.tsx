/** @jsxImportSource @perfectory/ui */
"use client";

import { formatAreaM2, formatNumber } from "@perfectory/korean";
import {
  InfoList,
  Panel,
  PanelName,
  PanelSection,
  Stack,
  Text,
  TextButton,
  toast,
} from "@perfectory/ui";
import { type Read, useExtra, useRead } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { courtAuction } from "@/features/parcel/facts/court-auction";
import { listings } from "@/features/parcel/facts/listings";
import { ListingRows } from "@/features/parcel/facts/listings/rows";
import { publicAuction } from "@/features/parcel/facts/public-auction";
import { realTransaction } from "@/features/parcel/facts/real-transaction";
import { complexQuery } from "@/lib/api/complexes";
import { mainZoning, type ParcelDocument, parcelQuery } from "@/lib/api/parcels";
import { useAddresses } from "@/lib/api/use-addresses";
import { useAside } from "@/lib/aside";
import type { ListingPage } from "@/lib/listings/platform";
import { lotOf } from "@/lib/listings/said";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { foundAt, type OfParcel } from "@/lib/parcels/place";
import { ReadPanel, ReadPart } from "../frame/read-panel";
import { Deals, Folds, useFolded } from "./land-facts";
import { Sales } from "./sale-rows";
import { ShareButton } from "./share";

/** 「12.3만」 */
const won = (price: number) =>
  formatNumber(price, { notation: "compact", maximumFractionDigits: 1 });

/** 땅 하나: 여기 나온 매물, 경매와 공매, 실거래, 그리고 공공 기록에 적힌 땅과 건물. */
export default function ParcelPanel({ id: pnu, place }: OfParcel): React.ReactElement {
  const t = useTranslations("find.parcel");
  const way = usePanelWay();
  const read = useRead(parcelQuery(pnu));
  const here = useRead(listings.query(pnu));
  const court = useExtra(useRead(courtAuction.query(pnu)), courtAuction.text.name);
  const onbid = useExtra(useRead(publicAuction.query(pnu)), publicAuction.text.name);
  const deals = useExtra(useRead(realTransaction.query(pnu)), realTransaction.text.name);
  const folded = useFolded(pnu);
  const [address = ""] = useAddresses([place?.current_code ?? pnu]);
  return (
    <ReadPanel
      title={t("title")}
      way={way}
      read={foundAt(read, place)}
      none={{ title: t("none"), what: t("noneWhat") }}
    >
      {(data) => (
        <Panel title={t("title")} actions={<ShareButton />} {...way}>
          <PanelSection>
            <Head address={address} data={data} complex={place?.enclosing_complex_id} />
          </PanelSection>
          <Here read={here} />
          <Sales pnu={pnu} court={court} onbid={onbid} />
          <Deals pnu={pnu} read={deals} land={data} />
          <PanelSection
            title={t("record")}
            side={
              <Text typography="caption" color="tertiary">
                {t("recordSide")}
              </Text>
            }
          >
            <Folds parcel={{ pnu, data, place }} reads={folded} />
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
      )}
    </ReadPanel>
  );
}

/** 이 땅에 나온 매물. */
function Here({ read }: { readonly read: Read<ListingPage> }) {
  const t = useTranslations("find.parcel");
  const unsaid = () => t("listingsHere");
  return (
    <PanelSection
      title={read.match({
        waiting: unsaid,
        lost: unsaid,
        read: ({ items: { length: count }, next_page_token: more }) =>
          count > 0 ? t(more ? "listingsMore" : "listings", { count }) : unsaid(),
      })}
    >
      <ReadPart read={read}>
        {({ items }) =>
          items.length > 0 ? (
            <ListingRows views={items} />
          ) : (
            <Text as="p" typography="body-small" color="tertiary">
              {t("noListings")}
            </Text>
          )
        }
      </ReadPart>
    </PanelSection>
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
  const around = useAside(useRead(complex ? complexQuery(complex) : null), "complex");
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
          [t("price"), price == null ? t("unsaid") : t("pricePerM2", { price: won(price) })],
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
