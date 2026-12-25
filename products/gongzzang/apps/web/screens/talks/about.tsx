/** @jsxImportSource @perfectory/ui */
"use client";

import type { Conversation } from "@perfectory/platform/member";
import { PressCard, Stack, Text } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { fetchListing, listingPanelKey } from "@/lib/listings/platform";
import { useListingPrice } from "@/lib/listings/price";
import { dotsOf } from "@/lib/map/dots-of";
import { parcelMediaStore } from "@/lib/media/parcel-media";
import { storedPhoto } from "@/lib/media/photo-src";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { ROUTES } from "@/lib/routes";
import { Thumb } from "@/parts/photos";
import { useOnMap } from "../frame/use-on-map";
import { useOther, useShortName } from "./who";

type Listing = NonNullable<Conversation["listing"]>;

export const listingQuery = (id: string) => ({
  queryKey: listingPanelKey(id),
  queryFn: ({ signal }: { signal: AbortSignal }) => fetchListing(id, signal),
  staleTime: 60_000,
});

/** 모두가 보는 매물의 첫 사진. */
export function Photo({ of }: { readonly of: Pick<Listing, "photo"> }): React.ReactElement | null {
  const photo = storedPhoto(of.photo ?? "");
  return photo && <Thumb store={parcelMediaStore()} photo={photo} />;
}

/** 무엇에 대한 이야기인지: 매물이거나 맡긴 의뢰. 글이 밀려도 위에 남아요. */
export function About({ of: talk }: { readonly of: Conversation }): React.ReactElement {
  const t = useTranslations("talks");
  const router = useRouter();
  const { role } = useOther()(talk);
  const { listing, request } = talk;
  if (listing) return <AboutListing listing={listing} role={role} mine={isMine(talk)} />;
  const lines = <Lines small={role} big={t("talk.seeDeal")} />;
  return request ? (
    <PressCard
      flat
      label={t("talk.seeDeal")}
      onPress={() => router.push(ROUTES.me.deal(request.request_id) as Route)}
    >
      {lines}
    </PressCard>
  ) : (
    lines
  );
}

/** 상대가 우리 매물을 보고 연락한 대화. */
export const isMine = ({ other, for_a_buyer }: Conversation) =>
  for_a_buyer || other.kind === "member";

function AboutListing({
  listing,
  role,
  mine,
}: {
  readonly listing: Listing;
  readonly role: string;
  readonly mine: boolean;
}) {
  const t = useTranslations("talks.talk");
  const words = useTranslations("listings.values.DealType");
  const router = useRouter();
  const { open } = usePanelStack();
  const priceOf = useListingPrice();
  const what = useShortName()(listing);
  const id = listing.listing_id;
  const { data: view } = useQuery({ ...listingQuery(id), enabled: listing.published });
  const price = view && `${words(view.listing.deal_type)} ${priceOf(view.listing)}`;
  const lines = (
    <Lines
      small={[role, what].filter(Boolean).join(" · ")}
      big={listing.published ? (price ?? what) : t("notShown")}
      photo={<Photo of={listing} />}
    />
  );
  // 내 매물은 손님에게 안 보여도 내 자리에서 열 수 있어요.
  const onPress = mine
    ? () => router.push(ROUTES.me.listing(id) as Route)
    : listing.published && (() => open({ kind: "listing", id, view: "summary" }));
  return (
    <>
      {view && <OnlyThis dots={dotsOf([view])} />}
      {onPress ? (
        <PressCard flat label={t("seeListing", { what })} onPress={onPress}>
          {lines}
        </PressCard>
      ) : (
        lines
      )}
    </>
  );
}

const nothing = () => {};

/** 이 판이 열려 있는 동안 지도에는 이야기하는 매물만 보여요. */
function OnlyThis({ dots }: { readonly dots: ReturnType<typeof dotsOf> }) {
  useOnMap({ listings: dots, complexes: [], settled: true, on: dots[0]?.id }, nothing);
  return null;
}

/** 작은 글 아래 큰 글, 옆에 사진. */
export function Lines({
  small,
  big,
  photo,
}: {
  readonly small: string;
  readonly big: string;
  readonly photo?: ReactNode;
}) {
  return (
    <Stack row gap="12" align="center">
      <Stack gap="4" grow>
        <Text typography="caption" color="tertiary">
          {small}
        </Text>
        <Text typography="body-small" strong>
          {big}
        </Text>
      </Stack>
      {photo}
    </Stack>
  );
}
