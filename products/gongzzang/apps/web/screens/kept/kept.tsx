/** @jsxImportSource @perfectory/ui */
"use client";

import {
  Button,
  Panel,
  type PanelCard,
  type PanelProps,
  Result,
  SegmentedControl,
  useNarrow,
} from "@perfectory/ui";
import type { Route } from "next";
import { useRouter, useSearchParams } from "next/navigation";
import { useKept } from "@/lib/data/interests";
import keptWords from "@/lib/i18n/messages/kept.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { Slot } from "@/parts/board";
import { useRecentListings } from "@/stores/recent";
import { Failed } from "../find/listing-list";
import { MapBoard } from "../frame/map-board";
import { useOnMap } from "../frame/use-on-map";
import { useKeptComplexes } from "./kept-complexes";
import { useListingRows } from "./listing-rows";

const useTranslations = translationsFrom(keptWords);

const SEES = ["listing", "complex", "recent"] as const;
type See = (typeof SEES)[number];
type Kept = ReturnType<typeof useKept>;

/** `/me/bookmarks`: 관심. 담은 매물과 담은 산업단지, 그리고 옆 메뉴가 없는 휴대폰에서는 최근 본 매물까지. */
export function KeptScreen(): React.ReactElement {
  return (
    <MapBoard>
      <Slot>
        <KeptPanel />
      </Slot>
    </MapBoard>
  );
}

/** 무엇을 보고 있는지는 주소에 남아요: 다시 불러오거나 판을 열고 돌아와도 그대로예요. */
function changeSee(see: See) {
  const url = new URL(window.location.href);
  url.searchParams.set("see", see);
  window.history.replaceState(null, "", url);
}

function KeptPanel() {
  const t = useTranslations("kept");
  const router = useRouter();
  const narrow = useNarrow();
  const asked = useSearchParams().get("see");
  const see = SEES.find((each) => each === asked && (each !== "recent" || narrow)) ?? "listing";
  // 셋을 오가도 뺀 것이 제자리에 남게, 담은 것은 판이 들고 있어요.
  const kept = { listing: useKept("listing"), complex: useKept("industrial_complex") };
  const recent = useRecentListings((state) => state.listings);
  const listings = useListingRows(
    see === "listing" ? kept.listing.ids : see === "recent" ? recent.map(({ id }) => id) : [],
    see === "listing" ? kept.listing.now : [],
  );
  const complexes = useKeptComplexes(
    see === "complex" ? kept.complex.ids : [],
    see === "complex" ? kept.complex.now : [],
  );
  useOnMap(
    see === "complex"
      ? { listings: [], complexes: kept.complex.now, settled: true }
      : { listings: listings.dots, complexes: [], settled: listings.settled },
  );

  const find = (layer?: "complex") => (
    <Button
      variant="weak"
      onPress={() =>
        router.push(`${ROUTES.listings.index}${layer ? `?layer=${layer}` : ""}` as Route)
      }
    >
      {t(layer ? "findComplex" : "find")}
    </Button>
  );
  const none = (action: React.ReactNode): PanelCard => ({
    id: "none",
    children: (
      <Result title={t(`none.${see}`)} description={t(`noneWhat.${see}`)} action={action} />
    ),
  });
  const bodyOf = ({ read, ids, now }: Kept, rows: readonly PanelCard[]) => {
    const items = read.isLoadingError
      ? [{ id: "failed", children: <Failed of={read.error} again={() => void read.refetch()} /> }]
      : ids.length === 0
        ? [none(find(see === "complex" ? "complex" : undefined))]
        : [...rows];
    const count = now.length;
    return {
      title: count > 0 ? t(`count.${see}`, { count }) : t(`some.${see}`),
      loading: read.isPending,
      items,
    };
  };
  const cards: NonNullable<PanelProps["cards"]> =
    see === "recent"
      ? {
          title: t("some.recent"),
          items: recent.length > 0 ? [...listings.rows] : [none(find())],
        }
      : bodyOf(kept[see], see === "listing" ? listings.rows : complexes);

  return (
    <Panel
      label={t("title")}
      title={
        <SegmentedControl
          label={t("see")}
          size="m"
          value={see}
          onChange={changeSee}
          items={SEES.filter((each) => each !== "recent" || narrow).map((value) => ({
            value,
            label: t(`tab.${value}`),
          }))}
        />
      }
      // 휴대폰에서는 아래 메뉴의 첫 화면이라 나가는 단추가 없어요.
      {...(!narrow && { onClose: () => router.push(ROUTES.listings.index as Route) })}
      cards={cards}
    />
  );
}
