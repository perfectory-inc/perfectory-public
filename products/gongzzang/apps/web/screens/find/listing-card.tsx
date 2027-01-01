/** @jsxImportSource @perfectory/ui */
"use client";

import { Badge, type PanelCard, Stack, Text } from "@perfectory/ui";
import { storedPhoto } from "@perfectory/ui/photo-src";
import { useRead } from "@perfectory/ui/read";
import { useTranslations } from "next-intl";
import { type ReactNode, useEffect } from "react";
import { complexIndexQuery } from "@/lib/api/complexes";
import { useAside } from "@/lib/aside";
import { formatPricePerPyeong } from "@/lib/listings/format";
import { kindOf, type ListingCard } from "@/lib/listings/platform";
import { useDealPrice } from "@/lib/listings/price";
import { shortTownOf, sizesOf } from "@/lib/listings/said";
import { dotsOf } from "@/lib/map/dots-of";
import { parcelMediaStore } from "@/lib/media/parcel-media";
import { HeartRoom, Split } from "@/parts/card";
import { Thumb } from "@/parts/photos";
import { useMapStore } from "@/stores/map";
import { Heart } from "./heart";

/** 통째가 아니면 무엇을 내놓았는지. 카드마다 건축물대장을 부르지 않으니 층과 호는 상세에서 말해요. */
function offeredAs({ listing: { scope, category, deal_type }, offered }: ListingCard) {
  if (scope === "building_only") return "buildingOnly";
  if (offered?.kind === "unit") return "unit";
  if (scope === "part") return "part";
  const unsaid = !scope && offered && category !== "land" && deal_type === "sale";
  return unsaid ? "landUnsaid" : null;
}

/** 「땅 3.3㎡당 850만」. 나눌 면적을 모르면 없어요. */
export function usePer(): (view: ListingCard) => string | null {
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
  view: ListingCard,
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
    const kind = [words(kindOf(view)), offeredAs(view) === "unit" && listing.category && t("unit")]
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
  readonly view: ListingCard;
  readonly kind: string;
  readonly price: string;
  readonly inComplex: boolean;
  readonly own?: ReactNode;
}) {
  const t = useTranslations("find.listing");
  const words = useTranslations("listings.values");
  const { listing, excerpt: said, photos } = view;
  const where = useWhere(view, inComplex);
  const pyeong = useMapStore((state) => state.pyeong);
  const sizes = sizesOf(useTranslations("find.card"), view, pyeong);
  const as = useOfferedAs(view);
  const per = usePer()(view);
  // 모두가 보는 매물이 아니면 이 회원에게만 열리는 표가 함께 와요.
  const photo = storedPhoto(view.photo ?? "", photos?.items[0]?.pass);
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
          {view.violation_on_register && <Badge color="red">{t("violation")}</Badge>}
          {as}
        </Stack>
      </Stack>
      {own ?? (photo ? <Thumb card store={parcelMediaStore()} photo={photo} /> : <HeartRoom />)}
    </Stack>
  );
}

/** 동네와, 호실이면 건물 이름, 아니면 산업단지. */
function useWhere(
  { address, building, enclosing_complex_id: id }: ListingCard,
  inComplex: boolean,
) {
  const t = useTranslations("find.card");
  const complexes = useAside(
    useRead(!inComplex && id !== null ? complexIndexQuery : null),
    "complex",
  );
  if (inComplex) return [building.name];
  return [
    address ? shortTownOf(address) : t("addressWait"),
    building.name ?? complexes?.complexes.find((one) => one.complex_id === id)?.name,
  ];
}

function useOfferedAs(card: ListingCard) {
  const t = useTranslations("find.card.as");
  const as = offeredAs(card);
  return (
    as && (
      <Badge color={as === "landUnsaid" ? "yellow" : "grey"}>
        {[t(as), as === "unit" && card.building.floor].filter(Boolean).join(" · ")}
      </Badge>
    )
  );
}
