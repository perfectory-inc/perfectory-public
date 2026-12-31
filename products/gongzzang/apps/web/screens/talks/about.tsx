/** @jsxImportSource @perfectory/ui */
"use client";

import type { Conversation } from "@perfectory/platform/member";
import { PressCard, Stack, Text } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import type { ReactNode } from "react";
import talksWords from "@/lib/i18n/messages/talks.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { fetchListing, listingPanelKey } from "@/lib/listings/platform";
import { useDealPrice } from "@/lib/listings/price";
import { dotsOf } from "@/lib/map/dots-of";
import { parcelMediaStore } from "@/lib/media/parcel-media";
import { storedPhoto } from "@/lib/media/photo-src";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { ROUTES } from "@/lib/routes";
import { Thumb } from "@/parts/photos";
import { useOnMap } from "../frame/use-on-map";
import { useOther, useShortName } from "./who";

const useTranslations = translationsFrom(talksWords);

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

/** 매물의 이름과 값. 지금 나와 있지 않으면 값 대신 볼 수 없다는 말이에요. */
function useOffer(listing: Listing) {
  const t = useTranslations("talks.talk");
  const priceOf = useDealPrice();
  const what = useShortName()(listing);
  const { published } = listing;
  const { data: view } = useQuery({ ...listingQuery(listing.listing_id), enabled: published });
  const price = view && priceOf(view.listing);
  return { view, what, big: published ? (price ?? what) : t("notShown") };
}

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
  const router = useRouter();
  const { open } = usePanelStack();
  const { view, what, big } = useOffer(listing);
  const id = listing.listing_id;
  const lines = (
    <Lines
      small={[role, what].filter(Boolean).join(" · ")}
      big={big}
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

/** 글로 보낸 매물. 지금 볼 수 없게 됐으면 그렇다고만 해요. */
export function Offered({ listing }: { readonly listing: Listing }): React.ReactElement {
  const t = useTranslations("talks");
  const { open } = usePanelStack();
  const { what, big } = useOffer(listing);
  const lines = (
    <Lines
      small={what}
      big={big}
      photo={<Photo of={listing} />}
      {...(listing.published && { act: t("offer.see") })}
    />
  );
  if (!listing.published) return lines;
  return (
    <PressCard
      flat
      label={t("talk.seeListing", { what })}
      onPress={() => open({ kind: "listing", id: listing.listing_id, view: "summary" })}
    >
      {lines}
    </PressCard>
  );
}

/** 작은 글 아래 큰 글, 옆에 사진. */
export function Lines({
  small,
  big,
  act,
  photo,
}: {
  readonly small: string;
  readonly big: string;
  /** 누르면 하는 일. */
  readonly act?: string;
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
        {act && (
          <Text typography="caption" color="brand">
            {act}
          </Text>
        )}
      </Stack>
      {photo}
    </Stack>
  );
}
