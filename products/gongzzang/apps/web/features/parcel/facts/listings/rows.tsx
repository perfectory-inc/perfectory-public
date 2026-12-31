/** @jsxImportSource @perfectory/ui */
"use client";

import { PressCard, Stack, Text } from "@perfectory/ui";
import { translationsFrom } from "@/lib/i18n/translations";
import { useOfferedParts } from "@/lib/listings/offered";
import { kindOf, type Listing, type ListingView } from "@/lib/listings/platform";
import { useDealPrice } from "@/lib/listings/price";
import { listingWords } from "@/lib/listings/words";
import { parcelMediaStore } from "@/lib/media/parcel-media";
import { storedPhoto } from "@/lib/media/photo-src";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { Thumb } from "@/parts/photos";
import text from "./ko.json";

const useTranslations = translationsFrom(listingWords, { parcel: { listings: text } });

/** The parcel's published listings: those of whole buildings and land first, then units in the order of the building. */
export function ListingRows({ views }: { views: readonly ListingView[] }) {
  const t = useTranslations("parcel.listings");
  const words = useTranslations("listings.values");
  const priceOf = useDealPrice();
  const { push } = usePanelStack();
  const spaces = views.flatMap(({ listing }) => listing.spaces);
  const partsOf = useOfferedParts(spaces);
  const inOrder = partsOf(spaces).flatMap((part) => part.spaces);
  const placeOf = (listing: Listing) =>
    inOrder.findIndex((space) => listing.spaces.includes(space));
  return (
    <Stack gap="24">
      {views
        .map(({ listing }) => listing)
        .sort((a, b) => placeOf(a) - placeOf(b))
        .map((listing) => {
          const [part, ...others] = partsOf(listing.spaces);
          const said = part && [
            others.length > 0 ? t("andMore", { name: part.name, count: others.length }) : part.name,
            ...(others.length > 0 ? [] : part.facts),
          ];
          const price = priceOf(listing);
          const kind = words(kindOf(listing));
          const photo = storedPhoto(listing.photos?.[0] ?? "");
          return (
            <PressCard
              key={listing.listing_id}
              flat
              label={[price, kind, ...(said ?? [])].join(", ")}
              onPress={() => push({ kind: "listing", id: listing.listing_id, view: "summary" })}
            >
              <Stack row gap="12" align="start">
                <Stack gap="4" grow>
                  <Text typography="body-small" strong>
                    {price}
                  </Text>
                  <Text typography="caption" color="tertiary">
                    {[kind, ...(said ?? [])].join(" · ")}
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
