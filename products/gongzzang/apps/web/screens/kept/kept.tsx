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
import { useTranslations } from "next-intl";
import { type Kept, useKept } from "@/lib/data/interests";
import { ROUTES } from "@/lib/routes";
import { Slot } from "@/parts/board";
import { useRecentListings } from "@/stores/recent";
import { MapBoard } from "../frame/map-board";
import { lostCard } from "../frame/read-panel";
import { useOnMap } from "../frame/use-on-map";
import { useKeptComplexes } from "./kept-complexes";
import { useListingRows } from "./listing-rows";

const SEES = ["listing", "complex", "recent"] as const;
type See = (typeof SEES)[number];
const NOTHING: Kept = { now: [], ids: [] };
/** 아는 만큼만. 못 읽은 것은 그 목록의 자리에서 말해요. */
const known = (kept: ReturnType<typeof useKept>) =>
  kept.match<Kept>({ waiting: () => NOTHING, lost: () => NOTHING, read: (all) => all });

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
  const [ofListings, ofComplexes] = [known(kept.listing), known(kept.complex)];
  const listings = useListingRows(
    see === "listing" ? ofListings.ids : see === "recent" ? recent.map(({ id }) => id) : [],
    see === "listing" ? ofListings.now : [],
  );
  const complexes = useKeptComplexes(see === "complex" ? ofComplexes : NOTHING);
  useOnMap(
    see === "complex"
      ? { listings: [], complexes: ofComplexes.now, settled: true }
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
  type Cards = NonNullable<PanelProps["cards"]>;
  const title = t(`some.${see}`);
  const cards: Cards =
    see === "recent"
      ? { title, items: recent.length > 0 ? [...listings.rows] : [none(find())] }
      : kept[see].match<Cards>({
          waiting: () => ({ title, loading: true, items: [] }),
          lost: (lost) => ({ title, items: [lostCard(lost)] }),
          read: ({ ids, now: { length: count } }) => ({
            title: count > 0 ? t(`count.${see}`, { count }) : title,
            items:
              ids.length === 0
                ? [none(find(see === "complex" ? "complex" : undefined))]
                : see === "listing"
                  ? listings.rows
                  : complexes,
          }),
        });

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
