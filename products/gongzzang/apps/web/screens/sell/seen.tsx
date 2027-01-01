/** @jsxImportSource @perfectory/ui */
"use client";

import { descriptionText } from "@perfectory/korean";
import { useAddresses } from "@/lib/api/use-addresses";
import { useListingLand } from "@/lib/listings/land";
import type { Listing } from "@/lib/listings/platform";
import {
  createListingBody,
  isPart,
  isUnit,
  keepsLand,
  type Photo,
  type SaidAnswers,
} from "@/lib/listings/schema";
import { OwnThumb } from "@/parts/photos";
import { useListingCard } from "../find/listing-card";

function kindOf(spaces: Listing["spaces"]) {
  if (spaces.every(isUnit)) return "unit";
  return spaces.some(isPart) ? "part" : "building";
}

/** 손님이 목록에서 볼 카드: 적은 답 그대로예요. */
export function Seen({
  answers,
  method,
}: {
  readonly answers: SaidAnswers;
  readonly method: Listing["transaction_method"];
}): React.ReactElement {
  const cardOf = useListingCard();
  const [address = ""] = useAddresses(answers.places.slice(0, 1));
  // 값을 매기는 것은 서비스라, 판과 때는 카드가 읽지 않는 빈 것이에요.
  const listing = {
    ...createListingBody(answers),
    transaction_method: method,
    listing_id: "",
    version: 0,
    updated_at: "",
    photos: [],
  } as unknown as Listing;
  const { spaces } = listing;
  const land = useListingLand(listing);
  const whole = answers.category === "land" || keepsLand(answers);
  const [photo] = answers.photos;
  return (
    <>
      {
        cardOf(
          {
            listing,
            address,
            area: {
              land_m2: whole ? (land?.total_m2 ?? null) : null,
              floor_m2: null,
              main: answers.category === "land" ? "land" : "floor",
            },
            building: { built_year: null, floor: null, name: null },
            enclosing_complex_id: null,
            enclosing_complex_name: null,
            zone_name: null,
            point: null,
            unit_price: null,
            pnu: null,
            offered:
              spaces.length > 0 ? { kind: kindOf(spaces), count: spaces.length, name: null } : null,
            excerpt: descriptionText(listing.description) || null,
            photo: null,
            violation_on_register: spaces.some((space) => space.violation_on_register),
          },
          { onPress: () => {}, own: <Own photo={photo} /> },
        ).children
      }
    </>
  );
}

const Own = ({ photo }: { readonly photo: Photo | undefined }) =>
  photo?.src ? <OwnThumb src={photo.src} /> : null;
