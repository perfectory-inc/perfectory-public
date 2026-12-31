/** @jsxImportSource @perfectory/ui */
"use client";

import { Panel, PanelSection, PressCard, SegmentedControl, useNarrow } from "@perfectory/ui";
import { useQuery } from "@tanstack/react-query";
import dynamic from "next/dynamic";
import { useTranslations } from "next-intl";
import { useEffect, useRef, useState } from "react";
import { fetchListing, listingPanelKey } from "@/lib/listings/platform";
import { townOf } from "@/lib/listings/said";
import { changeFind, useFind } from "@/lib/listings/use-find";
import { countText, useListings } from "@/lib/listings/use-listings";
import { boxOf, textOf } from "@/lib/map/in-sight";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { useLeavesMap } from "@/lib/panel/use-panel-way";
import { Board, Slot } from "@/parts/board";
import { Drawer } from "@/parts/drawer";
import { CountPill } from "@/parts/ground";
import { startOf, useMapStore } from "@/stores/map";
import { MapArea } from "../frame/map-board";
import { WaitingPanel, waitOn } from "../frame/waiting-panel";
import { useComplexCards, useComplexesInSight } from "./complex-list";
import { useListingCard } from "./listing-card";
import { useListingCards } from "./listing-list";
import { Opened } from "./opened";

const Filters = dynamic(() => import("./filters").then((loaded) => loaded.Filters), {
  loading: () => null,
});

/** 휴대폰의 목록이 멈추는 자리와, 다 올렸을 때 찾는 칸과 칩에 남기는 자리. */
const LIST_STOPS = [236, "52%"] as const;
const LIST_ROOM = 112;

/** 찾기: 지도, 지도에 보이는 것의 목록, 그리고 주소가 연 판. */
export function Find(): React.ReactElement {
  const { layer, spot } = useFind();
  const top = usePanelStack().stack.entries.at(-1);
  const half = useLeavesMap(top);
  const [listed, setListed] = useState(true);
  const [failed, setFailed] = useState(false);
  const picked = useMapStore((state) => state.picked);
  const narrow = useNarrow();
  // 서버와 첫 그림에서는 휴대폰인지 몰라요.
  const [known, setKnown] = useState(false);
  useEffect(() => {
    setKnown(true);
    return () => useMapStore.setState({ picked: null });
  }, []);
  const phone = known && narrow;
  const ground = useRef<HTMLDivElement>(null);
  // 목록은 지도를 기다리지 않아요: 지도가 보일 네모는 지도가 설 자리와 화면의 크기로 정해져요. 열린 판이 있으면 지도가 그것이
  // 보이게 옮겨 가니, 어디를 보일지는 지도가 말해요.
  // biome-ignore lint/correctness/useExhaustiveDependencies: 처음에 한 번이에요. 그 뒤로는 지도가 말해요.
  useEffect(() => {
    if (!known || top || !ground.current || useMapStore.getState().box === null) return;
    useMapStore.setState({ box: textOf(boxOf(startOf(spot), ground.current)) });
  }, [known]);
  const behind = known && (
    <MapArea first>
      {layer === "listing" && <Filters />}
      {!phone && !listed && !top && <Pill onOpen={() => setListed(true)} />}
    </MapArea>
  );
  const list = <List {...(!phone && { onClose: () => setListed(false) })} onFailed={setFailed} />;
  if (!phone) {
    // 휴대폰에서는 곧 다른 자리에 다시 서요: 알기 전에 열면 그 판이 읽는 것을 모두 두 번 물어요.
    const opened = known && top && <Opened entry={top} />;
    return (
      <Board ground={ground} behind={behind} opened={opened}>
        {(listed || top) && <Slot>{list}</Slot>}
      </Board>
    );
  }
  return (
    <Board ground={ground} behind={behind} opened={top && !half && <Opened entry={top} />}>
      <Drawer
        stops={LIST_STOPS}
        room={LIST_ROOM}
        onTabBar
        up={failed}
        reset={picked}
        covered={half}
      >
        {picked ? <Picked key={picked} id={picked} /> : list}
      </Drawer>
      {top && half && <Half entry={top} />}
    </Board>
  );
}

/** 휴대폰에서 지도를 남기고 반만 올라온 판. 끝까지 올려도 찾기 칸 아래에 서고, 끝까지 내리면 닫혀요. */
function Half({ entry }: Parameters<typeof Opened>[0]) {
  const { truncate } = usePanelStack();
  return (
    <Drawer stops={["56%"]} room={68} onTabBar onClose={() => truncate(0)} reset={entry.id}>
      <Opened entry={entry} />
    </Drawer>
  );
}

function List({
  onClose,
  onFailed,
}: {
  readonly onClose?: () => void;
  readonly onFailed: (failed: boolean) => void;
}) {
  const t = useTranslations("find.list");
  const { layer } = useFind();
  const head = {
    label: t("title"),
    title: (
      <SegmentedControl
        label={t("layer")}
        size="m"
        value={layer}
        onChange={(value) => changeFind({ layer: value })}
        items={[
          { value: "listing", label: t("listings") },
          { value: "complex", label: t("complexes") },
        ]}
      />
    ),
    ...(onClose && { onClose }),
  };
  return layer === "complex" ? (
    <Complexes head={head} onFailed={onFailed} />
  ) : (
    <Listings head={head} onFailed={onFailed} />
  );
}

type Body = {
  readonly head: { label: string; title: React.ReactNode; onClose?: () => void };
  readonly onFailed: (failed: boolean) => void;
};

function Listings({ head, onFailed }: Body) {
  const { cards, failed } = useListingCards();
  useEffect(() => onFailed(failed), [failed, onFailed]);
  return <Panel {...head} cards={cards} />;
}

function Complexes({ head, onFailed }: Body) {
  const { cards, failed } = useComplexCards();
  useEffect(() => onFailed(failed), [failed, onFailed]);
  return <Panel {...head} cards={cards} />;
}

/** 휴대폰의 지도에서 고른 매물 하나. 한 번 더 누르면 자세히 봐요. */
function Picked({ id }: { readonly id: string }) {
  const t = useTranslations("find.listing");
  const { open } = usePanelStack();
  const cardOf = useListingCard();
  const close = () => useMapStore.setState({ picked: null });
  const read = useQuery({
    queryKey: listingPanelKey(id),
    queryFn: ({ signal }) => fetchListing(id, signal),
    staleTime: 60_000,
  });
  if (!read.data) {
    return (
      <WaitingPanel
        title={t("title")}
        way={{ onClose: close }}
        read={waitOn(read)}
        none={{ title: t("none"), what: t("noneWhat") }}
      />
    );
  }
  const { address } = read.data;
  const card = cardOf(read.data, {
    onPress: () => open({ kind: "listing", id, view: "summary" }),
  });
  return (
    <Panel title={address ? townOf(address) : t("title")} onClose={close}>
      <PanelSection>
        <PressCard {...card} flat />
      </PanelSection>
    </Panel>
  );
}

/** 목록을 닫았을 때 여기 몇 개인지. 모르는 수는 적지 않아요. */
function Pill({ onOpen }: { readonly onOpen: () => void }) {
  const t = useTranslations("find.list");
  const { count } = useListings();
  const { complexes } = useComplexesInSight();
  return (
    <CountPill
      label={t("open")}
      onPress={onOpen}
      counts={[
        { name: t("listings"), count: count ? countText(count) : "" },
        { name: t("complexes"), count: complexes ? complexes.length.toLocaleString("ko-KR") : "" },
      ]}
    />
  );
}
