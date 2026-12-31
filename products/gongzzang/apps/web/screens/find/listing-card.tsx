/** @jsxImportSource @perfectory/ui */
"use client";

import { Badge, type PanelCard, Stack, Text } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import { type ReactNode, useEffect } from "react";
import { complexIndexQuery } from "@/lib/api/complexes";
import findCardWords from "@/lib/i18n/messages/find-card.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { formatAreaRound, formatPricePerPyeong } from "@/lib/listings/format";
import {
  descriptionText,
  kindOf,
  type Listing,
  type ListingView,
  violatesOn,
} from "@/lib/listings/platform";
import { useDealPrice } from "@/lib/listings/price";
import { isUnit } from "@/lib/listings/schema";
import { listingWords } from "@/lib/listings/words";
import { dotsOf } from "@/lib/map/dots-of";
import { parcelMediaStore } from "@/lib/media/parcel-media";
import { storedPhoto } from "@/lib/media/photo-src";
import { HeartRoom, Split } from "@/parts/card";
import { Thumb } from "@/parts/photos";
import { useMapStore } from "@/stores/map";
import { Heart } from "./heart";

const useTranslations = translationsFrom(findCardWords, listingWords);

/** 주소에서 지번을 뺀 동네. */
export const townOf = (address: string): string => address.replace(/\s(산\s?)?\d[\d-]*$/, "");

/** 좁은 줄에 적는 자리. 동네의 마지막 이름과 지번: 「가상동 12-3」. */
export function lotOf(address: string): string {
  const town = townOf(address);
  return `${town.split(" ").at(-1)}${address.slice(town.length)}`;
}

/** 카드에 적는 동네. 시·도는 빼요: 「안산시 단원구 성곡동」. 시·군·구가 없는 세종은 그대로 적어요. */
export const shortTownOf = (address: string): string =>
  townOf(address).replace(/^\S+\s(?=\S+\s)/, "");

/** 통째가 아니면 무엇을 내놓았는지. 카드마다 건축물대장을 부르지 않으니 층과 호는 상세에서 말해요. */
function offeredAs({ scope, spaces, category, deal_type }: Listing) {
  if (scope === "building_only") return "buildingOnly";
  if (spaces.length > 0 && spaces.every(isUnit)) return "unit";
  if (scope === "part") return "part";
  const unsaid = !scope && spaces.length > 0 && category !== "land" && deal_type === "sale";
  return unsaid ? "landUnsaid" : null;
}

/** 「땅 3.3㎡당 850만」. 나눌 면적을 모르면 없어요. */
export function usePer(): (view: ListingView) => string | null {
  const t = useTranslations("find.card");
  return ({ listing, unit_price }) =>
    unit_price &&
    t(listing.deal_type === "lease" ? "perMonth" : "per", {
      by: t(`by.${unit_price.by}`),
      price: formatPricePerPyeong(unit_price.krw_per_m2),
    });
}

type PressPanelCard = Extract<PanelCard, { onPress: () => void }>;

/** 목록의 매물 하나. 단지의 판에서는(`inComplex`) 어디인지 다시 적지 않아요. */
export function useListingCard({ inComplex = false } = {}): (
  view: ListingView,
  act: {
    readonly current?: boolean;
    readonly onPress: () => void;
    /** 아직 공개되지 않은 사진. */
    readonly own?: ReactNode;
  },
) => PressPanelCard {
  const t = useTranslations("find.card");
  const words = useTranslations("listings.values");
  const priceOf = useDealPrice();
  useEffect(() => () => useMapStore.setState({ pointed: null }), []);
  return (view, { current = false, onPress, own }) => {
    const { listing, address } = view;
    const kind = [
      words(kindOf(listing)),
      offeredAs(listing) === "unit" && listing.category && t("unit"),
    ]
      .filter(Boolean)
      .join(" ");
    const price = priceOf(listing);
    return {
      id: listing.listing_id,
      label: [`${kind} ${price}`, address].filter(Boolean).join(", "),
      current,
      onPress,
      onHoverChange: (over) =>
        useMapStore.setState({ pointed: (over && dotsOf([view])[0]) || null }),
      side: <Heart of="listing" id={listing.listing_id} />,
      children: <Body view={view} kind={kind} price={price} inComplex={inComplex} own={own} />,
    };
  };
}

/** 무엇·어디 → 값 → 면적 → 한마디 → 3.3㎡당 값과 꼬리표. */
function Body({
  view,
  kind,
  price,
  inComplex,
  own,
}: {
  readonly view: ListingView;
  readonly kind: string;
  readonly price: string;
  readonly inComplex: boolean;
  readonly own?: ReactNode;
}) {
  const t = useTranslations("find.listing");
  const words = useTranslations("listings.values");
  const { listing } = view;
  const where = useWhere(view, inComplex);
  const sizes = useSizes(view);
  const as = useOfferedAs(view);
  const per = usePer()(view);
  const said = descriptionText(listing.description);
  const photo = storedPhoto(listing.photos?.[0] ?? "");
  return (
    <Stack row gap="12" align="start">
      <Stack gap="4" grow>
        <Text typography="caption" color="secondary">
          <Split items={[kind, ...where]} />
        </Text>
        <Text typography="title-small">{price}</Text>
        <Text typography="body-small">
          <Split items={sizes} />
        </Text>
        {said && (
          <Text typography="body-small" color="tertiary" oneLine>
            {said}
          </Text>
        )}
        <Stack row gap="8" wrap>
          {per && (
            <Text typography="caption" color="tertiary">
              {per}
            </Text>
          )}
          {listing.transaction_method === "direct" && (
            <Badge color="blue">{words("TransactionMethod.direct")}</Badge>
          )}
          {violatesOn(listing) && <Badge color="red">{t("violation")}</Badge>}
          {as}
        </Stack>
      </Stack>
      {own ?? (photo ? <Thumb card store={parcelMediaStore()} photo={photo} /> : <HeartRoom />)}
    </Stack>
  );
}

/** 동네와, 호실이면 건물 이름, 아니면 산업단지. */
function useWhere(
  { address, building, enclosing_complex_id: id }: ListingView,
  inComplex: boolean,
) {
  const t = useTranslations("find.card");
  const complexes = useQuery({ ...complexIndexQuery, enabled: !inComplex && id !== null }).data;
  if (inComplex) return [building.name];
  return [
    address ? shortTownOf(address) : t("addressWait"),
    building.name ?? complexes?.complexes.find((one) => one.complex_id === id)?.name,
  ];
}

/** 토지와 건물의 넓이, 건물을 지은 해. 토지 매물이면 용도지역. */
function useSizes({ listing, area, building, zone_name }: ListingView) {
  const t = useTranslations("find.card");
  const pyeong = useMapStore((state) => state.pyeong);
  const size = (name: "land" | "floor", m2: number | null) =>
    m2 !== null && t(name, { area: formatAreaRound(m2, pyeong) });
  return [
    size("land", area.land_m2),
    size("floor", area.floor_m2),
    listing.category === "land"
      ? zone_name
      : building.built_year !== null && t("built", { year: building.built_year }),
  ];
}

function useOfferedAs({ listing, building }: ListingView) {
  const t = useTranslations("find.card.as");
  const as = offeredAs(listing);
  return (
    as && (
      <Badge color={as === "landUnsaid" ? "yellow" : "grey"}>
        {[t(as), as === "unit" && building.floor].filter(Boolean).join(" · ")}
      </Badge>
    )
  );
}
