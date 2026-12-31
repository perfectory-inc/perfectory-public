/** @jsxImportSource @perfectory/ui */
"use client";

import { formatPriceShort } from "@perfectory/korean";
import type { BrokerageNotice } from "@perfectory/platform/member";
import { organizationNoticeOptions } from "@perfectory/platform/member/query";
import {
  Alert,
  Badge,
  Button,
  IconButton,
  InfoList,
  Panel,
  PanelSection,
  PressCard,
  Result,
  SectionTabs,
  Skeleton,
  Stack,
  Text,
  TextButton,
} from "@perfectory/ui";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { type ReactNode, useEffect } from "react";
import { Group, Records, Rows } from "@/features/parcel/fact";
import { realTransaction } from "@/features/parcel/facts/real-transaction";
import { complexQuery } from "@/lib/api/complexes";
import { mainZoning, parcelQuery } from "@/lib/api/parcels";
import { formatDay } from "@/lib/data/business";
import { formatAreaRound } from "@/lib/listings/format";
import { useOfferedBadges } from "@/lib/listings/offered";
import {
  descriptionText,
  fetchListing,
  fetchListingPage,
  kindOf,
  type Listing,
  type ListingView,
  listingPanelKey,
  violatesOn,
} from "@/lib/listings/platform";
import { useDealPrice, useDealWord } from "@/lib/listings/price";
import { lineOf, lotOf } from "@/lib/listings/said";
import { parcelMediaStore } from "@/lib/media/parcel-media";
import { type MediaStore, type StoredFile, storedPhoto } from "@/lib/media/photo-src";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { parcelPlaceQuery, tellNumber } from "@/lib/parcels/place";
import { ROUTES } from "@/lib/routes";
import { parcelPanel } from "@/lib/search/data-api";
import { Split } from "@/parts/card";
import { Photos } from "@/parts/photos";
import { useMapStore } from "@/stores/map";
import { sawListing } from "@/stores/recent";
import { useContacting } from "../deals/contacting";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { Heart } from "./heart";
import { Deals, Folds, Lost, useFolded } from "./land-facts";
import { useListingCard, usePer } from "./listing-card";
import {
  useDealRows,
  useListingAddresses,
  useOfferedThings,
  useOfferedUnits,
  useTopFacilities,
} from "./listing-offer";
import { ShareButton } from "./share";

/** 매물 하나: 사진과 값, 거래 조건과 시설, 그 땅의 공공 기록, 그리고 올린 사무소. */
export default function ListingPanel({ id }: { readonly id: string }): React.ReactElement {
  const t = useTranslations("find.listing");
  const way = usePanelWay();
  const read = useQuery({
    queryKey: listingPanelKey(id),
    queryFn: ({ signal }) => fetchListing(id, signal),
    staleTime: 60_000,
  });
  const pnu = read.data?.listing.parcels[0]?.pnu;
  if (!read.data || !pnu) {
    return (
      <WaitingPanel
        title={t("title")}
        way={way}
        read={waitOn(read)}
        none={{ title: t("none"), what: t("noneWhat") }}
      />
    );
  }
  return <Sheet view={read.data} pnu={pnu} way={way} />;
}

/** 「최근 본 매물」에 이 매물을 적어요. */
function useSeen({ listing, address }: ListingView): void {
  const words = useTranslations("listings.values");
  const dealOf = useDealWord();
  const id = listing.listing_id;
  // 메뉴는 좁아서 동네의 마지막 이름과 지번, 그리고 매매가나 월세만 적어요.
  const label = [words(kindOf(listing)), address && lotOf(address)].filter(Boolean).join(" ");
  const won =
    listing.deal_type === "sale"
      ? listing.sale_price_krw
      : listing.monthly_rent_krw || listing.deposit_krw;
  const note = `${dealOf(listing)} ${formatPriceShort(won ?? 0)}`;
  useEffect(() => sawListing({ id, label, note }), [id, label, note]);
}

/** 탭의 이름도 이 매물이에요. 판을 닫으면 사이트의 이름이에요. */
function useTitled(view: ListingView): void {
  const t = useTranslations("meta");
  const title = t("of", { what: lineOf(useTranslations("listings"), view) });
  const site = t("title");
  useEffect(() => {
    document.title = title;
    return () => {
      document.title = site;
    };
  }, [title, site]);
}

function Sheet({
  view,
  pnu,
  way,
}: {
  readonly view: ListingView;
  /** 지도의 점과 주소가 되는 필지. */
  readonly pnu: string;
  readonly way: ReturnType<typeof usePanelWay>;
}) {
  const t = useTranslations("find.listing");
  const words = useTranslations("listings.values");
  const dealOf = useDealWord();
  const { push } = usePanelStack();
  const { listing } = view;
  const id = listing.listing_id;
  const brokered = listing.transaction_method === "brokerage";
  const organization_id = view.organization_id ?? "";
  const office = useQuery({
    ...organizationNoticeOptions({ path: { organization_id } }),
    enabled: brokered && organization_id !== "",
  });
  const parcel = useQuery(parcelQuery(pnu));
  const place = useQuery(parcelPlaceQuery(listing.parcels[0]?.place_id ?? pnu)).data;
  const trades = useQuery(realTransaction.query(pnu));
  const folded = useFolded(pnu);
  const deal = useDealRows(listing);
  const units = useOfferedUnits(listing);
  const things = useOfferedThings(view);
  const addresses = useListingAddresses(view);
  const { button, note, ask } = useContacting(view, office.data);
  useSeen(view);
  useTitled(view);
  const kind = words(kindOf(listing));
  const tabs = [
    "deal" as const,
    things.length > 0 && ("facility" as const),
    "place" as const,
    trades.data !== undefined && !parcel.isPending && ("trades" as const),
    parcel.data && ("land" as const),
  ].filter((tab) => typeof tab === "string");
  return (
    <Panel
      title={t("titleOf", { kind, deal: dealOf(listing) })}
      actions={
        <>
          {!button && <Heart head of="listing" id={id} />}
          <ShareButton path={ROUTES.listings.detail(id)} />
          <IconButton
            icon="flag"
            label={t("report")}
            onPress={() => push({ kind: "report", id, view: "summary" })}
          />
        </>
      }
      footer={button && <Foot id={id}>{button}</Foot>}
      note={note}
      ask={ask}
      {...way}
    >
      <Pictures view={view} name={kind} />
      <PanelSection>
        <Head view={view} address={addresses[0]} office={office.data?.name} pnu={pnu} />
      </PanelSection>
      <SectionTabs
        label={t("tabs")}
        items={tabs.map((tab) => ({ id: tab, label: t(`tab.${tab}`) }))}
      />
      <PanelSection id="deal" title={t("dealTitle")}>
        <Stack gap="16">
          <InfoList look="lines" rows={[...deal.rows]} />
          {units.length > 0 && <Records of={units} />}
          <LandLost reads={deal.reads} />
        </Stack>
      </PanelSection>
      {things.length > 0 && (
        <PanelSection id="facility" title={t("tab.facility")}>
          <Stack gap="24">
            {things.map(({ id, title, note, rows }) => (
              <Group key={id} title={title} note={note}>
                {rows.length > 0 && <Rows rows={rows} />}
              </Group>
            ))}
          </Stack>
        </PanelSection>
      )}
      <About of={listing} />
      <Where listing={listing} addresses={addresses} complex={place?.enclosing_complex_id} />
      <Deals
        id="trades"
        pnu={pnu}
        read={trades.data}
        land={parcel.isPending ? undefined : (parcel.data ?? null)}
      />
      <Lost reads={[{ fact: realTransaction, read: trades }, ...folded]} />
      {parcel.data && (
        <PanelSection id="land" title={t("tab.land")} side={<RecordOf view={view} />}>
          <Folds shut parcel={{ pnu, data: parcel.data, place }} reads={folded} />
        </PanelSection>
      )}
      {brokered && (
        <PanelSection title={t("office.title")}>
          <Office
            of={office.data}
            waiting={organization_id !== "" && office.isPending}
            again={() => void office.refetch()}
          />
        </PanelSection>
      )}
      <Near view={view} />
      <PanelSection>
        <Text as="p" typography="caption" color="tertiary">
          {t("notice")}
        </Text>
      </PanelSection>
    </Panel>
  );
}

/** 아래에 늘 있는 것: 하트와 연락하기. */
const Foot = ({ id, children }: { readonly id: string; readonly children: ReactNode }) => (
  <>
    <Heart foot of="listing" id={id} />
    {children}
  </>
);

/** 어느 땅의 기록인지. 필지가 여럿이면 맨 앞 필지예요. */
function RecordOf({ view: { listing, address } }: { readonly view: ListingView }) {
  const t = useTranslations("find.listing");
  return (
    <Text typography="caption" color="tertiary">
      {listing.parcels.length > 1 && address ? t("recordOf", { address }) : t("record")}
    </Text>
  );
}

/**
 * 모두가 보는 매물의 사진은 가장자리가 크기를 줄여 줘요. 그렇지 않은 매물은 이 회원에게만 잠깐 열리는 주소가 매물과
 * 함께 와요.
 */
function Pictures({ view, name }: { readonly view: ListingView; readonly name: string }) {
  const signed = new Map(view.photos?.items.map(({ key, url }) => [storedPhoto(key)?.sha256, url]));
  const store: MediaStore = view.photos
    ? { file: ({ sha256 }) => signed.get(sha256) ?? "" }
    : parcelMediaStore();
  const photos = (view.listing.photos ?? [])
    .map(storedPhoto)
    .filter((photo): photo is StoredFile => photo !== null);
  return <Photos store={store} photos={photos} name={name} />;
}

function Head({
  view,
  address,
  office,
  pnu,
}: {
  readonly view: ListingView;
  readonly address: string | undefined;
  readonly office: string | null | undefined;
  readonly pnu: string;
}) {
  const t = useTranslations("find.listing");
  const words = useTranslations("listings.values");
  const priceOf = useDealPrice();
  const perOf = usePer();
  const pyeong = useMapStore((state) => state.pyeong);
  const { listing, area } = view;
  const badges = useOfferedBadges(listing);
  const facilities = useTopFacilities(listing);
  const land = useQuery({ ...parcelQuery(pnu), enabled: listing.category === "land" }).data;
  const zone = land && mainZoning(land)?.zone_name;
  const road = land?.characteristics?.road_contact;
  const direct = listing.transaction_method === "direct";
  const violates = violatesOn(listing);
  const by = direct ? t("byMember") : office && t("byOffice", { office });
  return (
    <Stack gap="16">
      <Stack gap="4">
        <Text typography="body-small" color="secondary">
          {address}
        </Text>
        <Text as="h2" typography="title">
          {priceOf(listing)}
        </Text>
        <Text typography="body-small" color="tertiary">
          <Split
            items={[
              perOf(view),
              listing.price_negotiable && t("negotiable"),
              listing.published_at && t("posted", { day: formatDay(listing.published_at) }),
            ]}
          />
        </Text>
      </Stack>
      {(direct || violates || badges.length > 0 || listing.leaseback) && (
        <Stack row gap="8" wrap>
          {direct && <Badge color="blue">{words("TransactionMethod.direct")}</Badge>}
          {violates && <Badge color="red">{t("violation")}</Badge>}
          {badges.map((badge) => (
            <Badge key={badge}>{badge}</Badge>
          ))}
          {listing.leaseback && <Badge>{t("leaseback")}</Badge>}
        </Stack>
      )}
      <InfoList
        look="cells"
        rows={[
          area.land_m2 != null && [t("top.land"), formatAreaRound(area.land_m2, pyeong)],
          area.floor_m2 != null && [t("top.floor"), formatAreaRound(area.floor_m2, pyeong)],
          zone && [t("top.zone"), zone],
          road && [t("top.road"), road],
          ...facilities,
        ]}
      />
      <Stack row between gap="8">
        <Text typography="caption" color="tertiary">
          {by}
        </Text>
        <TextButton
          size="caption"
          color="neutral"
          underline
          onPress={() => useMapStore.setState({ pyeong: !pyeong })}
        >
          {t(pyeong ? "asM2" : "asPyeong")}
        </TextButton>
      </Stack>
    </Stack>
  );
}

/** 땅의 면적을 읽지 못한 것과, 적지 않은 것은 달라요. */
function LandLost({ reads }: Pick<ReturnType<typeof useDealRows>, "reads">) {
  const t = useTranslations("find.listing");
  const lost = reads.filter(({ isError }) => isError);
  if (lost.length === 0) return null;
  return (
    <Stack gap="12">
      <Alert color="red" icon="warning">
        {t("landLost")}
      </Alert>
      <Button
        block
        size="s"
        color="neutral"
        variant="weak"
        onPress={() => {
          for (const read of lost) void read.refetch();
        }}
      >
        {t("again")}
      </Button>
    </Stack>
  );
}

/** 올린 분이 적은 설명과 꼬리말. */
function About({ of: { description, tags = [] } }: { readonly of: Listing }) {
  const t = useTranslations("find.listing");
  const about = descriptionText(description, "\n");
  if (about === "" && tags.length === 0) return null;
  return (
    <PanelSection title={t("about")}>
      <Stack gap="8">
        <Text as="p" typography="body-small" color="secondary" lines>
          {about}
        </Text>
        <Text typography="caption" color="tertiary">
          {tags.map((tag) => `#${tag.replace(/^#+/, "")}`).join(" ")}
        </Text>
      </Stack>
    </PanelSection>
  );
}

function Where({
  listing: { parcels },
  addresses,
  complex,
}: {
  readonly listing: Listing;
  readonly addresses: readonly string[];
  readonly complex: string | null | undefined;
}) {
  const t = useTranslations("find.listing");
  const { push } = usePanelStack();
  const around = useQuery({ ...complexQuery(complex ?? ""), enabled: Boolean(complex) }).data;
  const client = useQueryClient();
  const open = (lot: Listing["parcels"][number]) => {
    const panel = parcelPanel(lot);
    if (!panel) return;
    tellNumber(client, panel.id, lot.pnu);
    push(panel);
  };
  const [only, ...others] = parcels;
  return (
    <PanelSection
      id="place"
      title={t("tab.place")}
      side={
        only &&
        others.length === 0 && (
          <TextButton size="caption" color="neutral" onPress={() => open(only)}>
            {t("openParcel")}
          </TextButton>
        )
      }
    >
      <InfoList
        look="lines"
        rows={[
          [
            t("address"),
            others.length === 0 ? (
              addresses[0]
            ) : (
              <Stack key="lots" gap="8" align="end">
                {parcels.map((lot, at) => (
                  <TextButton key={lot.pnu} onPress={() => open(lot)}>
                    {addresses[at]}
                  </TextButton>
                ))}
              </Stack>
            ),
          ],
          around != null && [
            t("complex"),
            <TextButton
              key="complex"
              onPress={() => complex && push({ kind: "complex", id: complex, view: "summary" })}
            >
              {around.name}
            </TextButton>,
          ],
        ]}
      />
    </PanelSection>
  );
}

/** 중개 매물에 늘 적어야 하는 다섯 가지. 읽지 못하면 말없이 빠지지 않아요. */
function Office({
  of,
  waiting,
  again,
}: {
  readonly of: BrokerageNotice | undefined;
  readonly waiting: boolean;
  readonly again: () => void;
}) {
  const t = useTranslations("find.listing.office");
  const tAgain = useTranslations("find.listing");
  if (waiting) return <Skeleton size="block" />;
  if (!of) {
    return (
      <Result
        failed
        title={t("failed")}
        description={t("failedWhat")}
        action={
          <Button size="s" color="neutral" variant="weak" onPress={again}>
            {tAgain("again")}
          </Button>
        }
      />
    );
  }
  return (
    <InfoList
      look="lines"
      rows={[
        [t("name"), of.name ?? t("unsaid")],
        [t("owner"), of.representative_name ?? t("unsaid")],
        [t("number"), of.registration_number],
        [t("address"), of.address ?? t("unsaid")],
        [t("phone"), of.phone ?? t("unsaid")],
      ]}
    />
  );
}

/** 이만큼 떨어진 데까지가 근처예요(도). 10km 남짓이에요. */
const AROUND = 0.1;
const NEAR = 3;

/** 근처에 나온 같은 종류, 같은 거래의 매물. 곁다리라 읽지 못하면 말하지 않아요. */
function Near({ view: { listing, point } }: { readonly view: ListingView }) {
  const t = useTranslations("find.listing");
  const { push } = usePanelStack();
  const cardOf = useListingCard();
  const { listing_id: id, category, deal_type } = listing;
  const [lon, lat] = point ?? [];
  const read = useQuery({
    queryKey: ["panel", "listing", "near", id],
    enabled: category !== undefined && lon !== undefined && lat !== undefined,
    staleTime: 60_000,
    queryFn: ({ signal }) => {
      const box = [
        Number(lon) - AROUND,
        Number(lat) - AROUND,
        Number(lon) + AROUND,
        Number(lat) + AROUND,
      ];
      return fetchListingPage(
        {
          filters: { category: [category ?? ""], deal_type: [deal_type] },
          box: box.map((edge) => edge.toFixed(4)).join(","),
        },
        { page_size: NEAR + 1 },
        signal,
      );
    },
  });
  const others = (read.data?.items ?? [])
    .filter((one) => one.listing.listing_id !== id)
    .slice(0, NEAR);
  if (others.length === 0) return null;
  return (
    <PanelSection title={t("near")}>
      <Stack gap="24">
        {others.map((view) => {
          const { id, ...card } = cardOf(view, {
            onPress: () => push({ kind: "listing", id: view.listing.listing_id, view: "summary" }),
          });
          return <PressCard key={id} {...card} flat />;
        })}
      </Stack>
    </PanelSection>
  );
}
