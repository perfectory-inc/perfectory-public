/** @jsxImportSource @perfectory/ui */
"use client";

import { formatNumber } from "@perfectory/korean";
import { Panel, PanelSection, PressCard, SegmentedControl, useNarrow } from "@perfectory/ui";
import { useRead } from "@perfectory/ui/read";
import dynamic from "next/dynamic";
import { useTranslations } from "next-intl";
import { memo, Suspense, useCallback, useEffect, useRef, useState } from "react";
import { CAPITAL, saysNoPlace } from "@/lib/listings/asks";
import { listingQuery } from "@/lib/listings/platform";
import { townOf } from "@/lib/listings/said";
import { changeFind, useFind } from "@/lib/listings/use-find";
import { countText, useInCapital, useListingCount } from "@/lib/listings/use-listings";
import { boxOf, textOf } from "@/lib/map/in-sight";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { useLeavesMap } from "@/lib/panel/use-panel-way";
import { Board, Slot } from "@/parts/board";
import { Drawer } from "@/parts/drawer";
import { CountPill } from "@/parts/ground";
import { startOf, useMapStore } from "@/stores/map";
import { MapArea } from "../frame/map-board";
import { ReadPanel } from "../frame/read-panel";
import { useComplexCards, useComplexesInSight } from "./complex-list";
import { useListingCard } from "./listing-card";
import { useListHead, useListingCards } from "./listing-list";
import { Given, Opened } from "./opened";

const Filters = dynamic(() => import("./filters").then((loaded) => loaded.Filters), {
  loading: () => null,
});

/** 휴대폰의 목록이 멈추는 자리와, 다 올렸을 때 찾는 칸과 칩에 남기는 자리. */
const LIST_STOPS = [236, "52%"] as const;
const LIST_ROOM = 112;

/** 찾기: 지도, 지도에 보이는 것의 목록, 그리고 주소가 연 판. */
export function Find(): React.ReactElement {
  const find = useFind();
  const { layer, spot } = find;
  const { stack, truncate } = usePanelStack();
  const top = stack.entries.at(-1);
  const half = useLeavesMap(top);
  const [listed, setListed] = useState(true);
  const [failed, setFailed] = useState(false);
  const picked = useMapStore((state) => state.picked);
  const phone = useNarrow();
  useEffect(() => () => useMapStore.setState({ picked: null }), []);
  const ground = useRef<HTMLDivElement>(null);
  // 목록은 지도를 기다리지 않아요: 처음 온 사람은 수도권을 보고, 지도가 설 자리를 알면 보일 네모는 그 자리와 화면의 크기로
  // 정해져요. 열린 판이 있으면 지도가 그것이 보이게 옮겨 가니, 어디를 보일지는 지도가 말해요.
  // biome-ignore lint/correctness/useExhaustiveDependencies: 처음에 한 번이에요. 그 뒤로는 지도가 말해요.
  useEffect(() => {
    const { box, spot: left } = useMapStore.getState();
    if (top || !ground.current || box === null) return;
    const first = left === null && saysNoPlace(find);
    useMapStore.setState({
      box: first ? CAPITAL : textOf(boxOf(startOf(spot), ground.current)),
    });
  }, []);
  const behind = (
    <MapArea first>
      {layer === "listing" && <Filters />}
      {!phone && !listed && !top && <Pill onOpen={() => setListed(true)} />}
    </MapArea>
  );
  // 첫째 판을 닫으면 그 옆에 열린 판도 함께 닫혀요.
  const onClose = useCallback(() => {
    setListed(false);
    truncate(0);
  }, [truncate]);
  const list = <List onClose={phone ? undefined : onClose} onFailed={setFailed} />;
  if (!phone) {
    return (
      <Board ground={ground} behind={behind} opened={top && <Opened entry={top} />}>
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

/** `memo`: 서버가 그린 목록은 그 코드가 올 때까지 그대로 보여요(`Opened` 와 같은 까닭이에요). */
const List = memo(function List({
  onClose,
  onFailed,
}: {
  readonly onClose: (() => void) | undefined;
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
    <Suspense fallback={<Coming head={head} />}>
      <Given to="list">
        <Listings head={head} onFailed={onFailed} />
      </Given>
    </Suspense>
  );
});

type Body = {
  readonly head: { label: string; title: React.ReactNode; onClose?: () => void };
  readonly onFailed: (failed: boolean) => void;
};

/** 서버가 아직 읽는 목록의 자리. */
function Coming({ head }: Pick<Body, "head">) {
  return <Panel {...head} cards={{ ...useListHead(), loading: true, items: [] }} />;
}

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
  return (
    <ReadPanel
      title={t("title")}
      way={{ onClose: close }}
      read={useRead(listingQuery(id))}
      none={{ title: t("none"), what: t("noneWhat") }}
    >
      {(view) => (
        <Panel title={view.address ? townOf(view.address) : t("title")} onClose={close}>
          <PanelSection>
            <PressCard
              {...cardOf(view, { onPress: () => open({ kind: "listing", id, view: "summary" }) })}
              flat
            />
          </PanelSection>
        </Panel>
      )}
    </ReadPanel>
  );
}

/** 목록을 닫았을 때 여기 몇 개인지. 모르는 수는 적지 않아요. */
function Pill({ onOpen }: { readonly onOpen: () => void }) {
  const t = useTranslations("find.list");
  const count = useListingCount();
  const capital = useInCapital();
  const complexes = useComplexesInSight();
  const unsaid = () => "";
  return (
    <CountPill
      label={t("open")}
      onPress={onOpen}
      counts={[
        {
          name: t(capital ? "capital" : "listings"),
          count: count.match({
            waiting: unsaid,
            lost: unsaid,
            read: (all) => (all ? countText(all) : ""),
          }),
        },
        {
          name: t("complexes"),
          count: complexes.match({
            waiting: unsaid,
            lost: unsaid,
            read: ({ length }) => formatNumber(length),
          }),
        },
      ]}
    />
  );
}
