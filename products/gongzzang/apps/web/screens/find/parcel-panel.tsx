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
import { type Read, useRead } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { Quiet } from "@/features/parcel/fact";
import { listings } from "@/features/parcel/facts/listings";
import { ListingRows } from "@/features/parcel/facts/listings/rows";
import { wordOf } from "@/lib/i18n/word-of";
import type { ListingPage } from "@/lib/listings/platform";
import { lotOf } from "@/lib/listings/said";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { addressOf } from "@/lib/parcels/address";
import { type Parcel, saidOf } from "@/lib/parcels/parcel";
import type { OfParcel } from "@/lib/parcels/use-parcel";
import { ReadPart } from "../frame/read-panel";
import { Deals, Folds } from "./land-facts";
import { Sales } from "./sale-rows";
import { ShareButton } from "./share";

/** 「12.3만」 */
const won = (price: number) =>
  formatNumber(price, { notation: "compact", maximumFractionDigits: 1 });

/** 땅 하나: 여기 나온 매물, 경매와 공매, 실거래, 그리고 공공 기록에 적힌 땅과 건물. */
export default function ParcelPanel({ parcel }: OfParcel): React.ReactElement {
  const t = useTranslations("find.parcel");
  const here = useRead(listings.query(parcel));
  return (
    <Panel title={t("title")} actions={<ShareButton />} {...usePanelWay()}>
      <PanelSection>
        <Head parcel={parcel} />
      </PanelSection>
      <Here read={here} />
      <Sales parcel={parcel} />
      <Deals pnu={parcel.pnu} parcel={parcel} />
      <PanelSection
        title={t("record")}
        side={
          <Text typography="caption" color="tertiary">
            {t("recordSide")}
          </Text>
        }
      >
        <Folds parcel={parcel} />
      </PanelSection>
      <PanelSection>
        <Stack gap="8" align="start">
          <CopyNumber pnu={parcel.pnu} />
          <Text as="p" typography="caption" color="tertiary">
            {t("notice")}
          </Text>
        </Stack>
      </PanelSection>
    </Panel>
  );
}

/** 있지만 지금은 내지 않는 자료의 이름들. 적지 않으면 없는 것으로 읽혀요. */
function Withheld({ of: { sections } }: { readonly of: Parcel }) {
  const t = useTranslations("find.parcel");
  const names = Object.entries(sections).flatMap(([name, section]) =>
    section.state === "withheld" ? (wordOf(t, `sections.${name}`) ?? []) : [],
  );
  return names.length > 0 && <Quiet>{t("withheld", { names: names.join(", ") })}</Quiet>;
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

function Head({ parcel }: { readonly parcel: Parcel }) {
  const t = useTranslations("find.parcel");
  const { push } = usePanelStack();
  const { complex } = parcel;
  const address = addressOf(parcel);
  // 판의 이름은 동네의 마지막 이름과 지번이고, 그 위의 지역은 두 번 말하지 않아요.
  const lot = lotOf(address);
  const region = address.slice(0, -lot.length).trim();
  const area = saidOf(parcel, "land_register")?.area_m2;
  const price = saidOf(parcel, "official_price")?.price_per_m2;
  return (
    <Stack gap="16">
      <Stack gap="4" align="start">
        {region && (
          <Text typography="body-small" color="secondary">
            {region}
          </Text>
        )}
        <PanelName>{lot}</PanelName>
        {complex && (
          <TextButton
            size="body-small"
            onPress={() => push({ kind: "complex", id: complex.complex_id, view: "summary" })}
          >
            {complex.name}
          </TextButton>
        )}
      </Stack>
      <InfoList
        look="cells"
        rows={[
          [t("area"), area == null ? t("unsaid") : formatAreaM2(area)],
          [t("zone"), saidOf(parcel, "land_use_plan")?.main_zone?.zone_name ?? t("unsaid")],
          [t("price"), price == null ? t("unsaid") : t("pricePerM2", { price: won(price) })],
        ]}
      />
      <Withheld of={parcel} />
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
