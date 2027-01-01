/** @jsxImportSource @perfectory/ui */
"use client";

import { formatArea } from "@perfectory/korean";
import { PressCard, Stack, Text } from "@perfectory/ui";
import { storedPhoto } from "@perfectory/ui/photo-src";
import { useTranslations } from "next-intl";
import { useWhichOffered } from "@/lib/listings/offered";
import { kindOf, type ListingCard } from "@/lib/listings/platform";
import { useDealPrice } from "@/lib/listings/price";
import { parcelMediaStore } from "@/lib/media/parcel-media";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { Thumb } from "@/parts/photos";

const KINDS = ["building", "unit", "part"];
const rankOf = ({ offered }: ListingCard) => KINDS.indexOf(offered?.kind ?? "building");
const nameOf = ({ offered }: ListingCard) => offered?.name ?? "";

/** The area of the one unit or part a listing offers. */
const areaOf = ({ offered, area: { floor_m2: area } }: ListingCard) =>
  offered && offered.kind !== "building" && offered.count === 1 && area !== null
    ? [formatArea(area)]
    : [];

/** The parcel's published listings: those of whole buildings and land first, then units by their names. */
export function ListingRows({ views }: { views: readonly ListingCard[] }) {
  const words = useTranslations("listings.values");
  const priceOf = useDealPrice();
  const whichOf = useWhichOffered();
  const { push } = usePanelStack();
  return (
    <Stack gap="24">
      {views
        .toSorted(
          (a, b) =>
            rankOf(a) - rankOf(b) || nameOf(a).localeCompare(nameOf(b), "ko", { numeric: true }),
        )
        .map((view) => {
          const { listing_id: id } = view.listing;
          const price = priceOf(view.listing);
          const said = [words(kindOf(view)), ...whichOf(view), ...areaOf(view)];
          const photo = storedPhoto(view.photo ?? "", view.photos?.items[0]?.pass);
          return (
            <PressCard
              key={id}
              flat
              label={[price, ...said].join(", ")}
              onPress={() => push({ kind: "listing", id, view: "summary" })}
            >
              <Stack row gap="12" align="start">
                <Stack gap="4" grow>
                  <Text typography="body-small" strong>
                    {price}
                  </Text>
                  <Text typography="caption" color="tertiary">
                    {said.join(" · ")}
                  </Text>
                </Stack>
                {photo && <Thumb store={parcelMediaStore()} photo={photo} />}
              </Stack>
            </PressCard>
          );
        })}
    </Stack>
  );
}
