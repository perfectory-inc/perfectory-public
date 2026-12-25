/** @jsxImportSource @perfectory/ui */
"use client";

import { Badge, type PanelCard, Stack, Text } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { formatAreaRound, formatPricePerPyeong } from "@/lib/listings/format";
import { descriptionText, kindOf, type Listing, type ListingView } from "@/lib/listings/platform";
import { useListingPrice } from "@/lib/listings/price";
import { isUnit } from "@/lib/listings/schema";
import { parcelMediaStore } from "@/lib/media/parcel-media";
import { storedPhoto } from "@/lib/media/photo-src";
import { Split } from "@/parts/card";
import { Thumb } from "@/parts/photos";
import { useMapStore } from "@/stores/map";
import { Heart } from "./heart";

/** 주소에서 지번을 뺀 동네. */
export const townOf = (address: string): string => address.replace(/\s(산\s?)?\d[\d-]*$/, "");

/** 통째가 아니면 무엇을 내놓았는지. 카드마다 건축물대장을 부르지 않으니 층과 호는 상세에서 말해요. */
function offeredAs({ scope, spaces, category, deal_type }: Listing) {
  if (scope === "building_only") return "buildingOnly";
  if (spaces.length > 0 && spaces.every(isUnit)) return "unit";
  if (scope === "part") return "part";
  const unsaid = !scope && spaces.length > 0 && category !== "land" && deal_type === "sale";
  return unsaid ? "landUnsaid" : null;
}

/** 「땅 3.3㎡당 850만원」. 나눌 면적을 모르면 없어요. */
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

/** 목록의 매물 하나: 무엇·어디 → 값 → 면적 → 한마디 → 3.3㎡당 값과 꼬리표. */
export function useListingCard(): (
  view: ListingView,
  act: { readonly current?: boolean; readonly onPress: () => void },
) => PressPanelCard {
  const t = useTranslations("find.card");
  const words = useTranslations("listings.values");
  const priceOf = useListingPrice();
  const perOf = usePer();
  const pyeong = useMapStore((state) => state.pyeong);
  return (view, { current = false, onPress }) => {
    const { listing, address, area } = view;
    const as = offeredAs(listing);
    const kind = [words(kindOf(listing)), as === "unit" && listing.category && t("unit")]
      .filter(Boolean)
      .join(" ");
    const price = `${words(`DealType.${listing.deal_type}`)} ${priceOf(listing)}`;
    const said = descriptionText(listing.description);
    const photo = storedPhoto(listing.photos?.[0] ?? "");
    const per = perOf(view);
    return {
      id: listing.listing_id,
      label: [`${kind} ${price}`, address].filter(Boolean).join(", "),
      current,
      onPress,
      side: <Heart listing={listing.listing_id} />,
      children: (
        <Stack row gap="12" align="start">
          <Stack gap="4" grow>
            <Text typography="caption" color="secondary">
              <Split items={[kind, address ? townOf(address) : t("addressWait")]} />
            </Text>
            <Text typography="title-small">{price}</Text>
            <Text typography="body-small">
              <Split
                items={[
                  area.land_m2 != null &&
                    t("land", { area: formatAreaRound(area.land_m2, pyeong) }),
                  area.floor_m2 != null &&
                    t("floor", { area: formatAreaRound(area.floor_m2, pyeong) }),
                ]}
              />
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
              {as && <Badge color={as === "landUnsaid" ? "yellow" : "grey"}>{t(`as.${as}`)}</Badge>}
            </Stack>
          </Stack>
          {photo && <Thumb card store={parcelMediaStore()} photo={photo} />}
        </Stack>
      ),
    };
  };
}
