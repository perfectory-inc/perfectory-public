/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert, Button, Result, useNarrow } from "@perfectory/ui";
import { ErrorBoundary } from "@suspensive/react";
import dynamic from "next/dynamic";
import { useTranslations } from "next-intl";
import { type ReactNode, useEffect, useState } from "react";
import { useFind } from "@/lib/listings/use-find";
import { inSight } from "@/lib/map/bring-to-sight";
import { useListingMap } from "@/lib/map/use-listing-map";
import { usePanelStack } from "@/lib/panel/use-panel-stack";
import { Ground, OnGround, UnderChips } from "@/parts/ground";
import { useMapStore } from "@/stores/map";
import { LayerBroken, LayersOn } from "./layers";
import { MapTools } from "./map-tools";

/** 켤 때만 받아요. */
const DealLayer = dynamic(() => import("./deal-layer"), { loading: () => null });

type Props = {
  readonly mapKey: string;
  /** 지도가 첫 화면이에요: 주소에 자리를 적고, 휴대폰에서는 누른 매물을 카드로 먼저 보여요. */
  readonly first?: boolean;
  /** 지도 위에 더 놓을 것: 조건의 칩, 목록을 여는 알약. */
  readonly children?: ReactNode;
};

/** 지도와 그 위의 것들. 못 그린 지도는 「다시 불러오기」로, 그림을 잃은 지도는 저절로 새 자리에 새로 그려요. */
export default function ListingMap(props: Props): React.ReactElement {
  const [attempt, setAttempt] = useState(0);
  return <OneMap key={attempt} {...props} again={() => setAttempt(attempt + 1)} />;
}

function OneMap({
  mapKey,
  first = false,
  children,
  again,
}: Props & { readonly again: () => void }) {
  const t = useTranslations("find.map");
  const narrow = useNarrow();
  const { stack, open } = usePanelStack();
  const picked = useMapStore((state) => state.picked);
  const priced = useMapStore((state) => state.layers.deals.kinds.length > 0);
  const opened = stack.entries.findLast(({ kind }) => kind === "listing")?.id;
  const { container, drawn, failed } = useListingMap({
    mapKey,
    find: useFind(),
    addressed: first,
    marked: opened ?? picked ?? undefined,
    again,
    onListing: (id) => {
      const own = useMapStore.getState().kept?.onListing;
      if (own) own(id);
      else if (narrow && first) useMapStore.setState({ picked: id });
      else open({ kind: "listing", id, view: "summary" });
    },
  });
  // 판들은 주소와 함께 바뀌고, 지도 위의 것들은 판이 남긴 자리에 서요.
  const [left, setLeft] = useState(0);
  useEffect(() => {
    if (container.current) setLeft(inSight(container.current).left);
  });
  return (
    <Ground map={container} left={left}>
      {children}
      {drawn && (
        <LayersOn>
          <ErrorBoundary fallback={<LayerBroken />}>
            {priced && <DealLayer {...drawn} />}
          </ErrorBoundary>
        </LayersOn>
      )}
      {drawn && <MapTools {...drawn} />}
      {failed === "map_raster_fallback" && (
        <UnderChips>
          <Alert title={t("weak")}>{t(narrow ? "weakWhatPhone" : "weakWhat")}</Alert>
        </UnderChips>
      )}
      {failed && failed !== "map_raster_fallback" && (
        <OnGround>
          <Result
            failed
            title={t("failed")}
            description={t("failedWhat")}
            action={
              <Button color="neutral" variant="weak" onPress={again}>
                {t("again")}
              </Button>
            }
          />
        </OnGround>
      )}
    </Ground>
  );
}
