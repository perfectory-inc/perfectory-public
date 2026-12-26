/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, Panel, PanelSection, Result, Skeleton } from "@perfectory/ui";
import { ErrorBoundary } from "@suspensive/react";
import { useTranslations } from "next-intl";
import { type ComponentType, lazy, Suspense } from "react";
import { reportFault } from "@/lib/faults";
import type { PanelStackEntry } from "@/lib/panel/types";
import { usePanelWay } from "@/lib/panel/use-panel-way";

type View = {
  [One in PanelStackEntry as One["kind"]]: `${One["kind"]}.${One["view"]}`;
}[PanelStackEntry["kind"]];
type One = ComponentType<{ readonly id: string }>;

/** 판과, 그 판이 읽는 필지 사실들의 말. */
function told(load: () => Promise<{ default: One }>): One {
  return lazy(async () => {
    const [{ default: Told }, { FactWords }] = await Promise.all([
      load(),
      import("@/features/parcel/fact-words"),
    ]);
    return {
      default: (props) => (
        <FactWords>
          <Told {...props} />
        </FactWords>
      ),
    };
  });
}

/** 주소의 `?p=` 가 여는 판들. 연 것의 코드만 받아요. */
export const PANELS: Record<View, One> = {
  "parcel.summary": told(() => import("./parcel-panel")),
  "parcel.trades": told(() => import("./trades-panel")),
  "building.summary": told(() => import("./building-panel")),
  "sale.summary": told(() => import("./sale-panel")),
  "complex.summary": lazy(() => import("./complex-panel")),
  "town.summary": told(() => import("./town-panel")),
  "listing.summary": told(() => import("./listing-panel")),
  "report.summary": lazy(() => import("./report-panel")),
  "entrust.summary": lazy(() => import("../deals/entrust-panel")),
};

/** 주소가 연 판 하나. 겹쳐 열린 것 가운데 맨 위의 것이고, 뒤로 가면 그 아래 것이에요. */
export function Opened({ entry }: { readonly entry: PanelStackEntry }): React.ReactElement {
  const view = `${entry.kind}.${entry.view}` as View;
  const One = PANELS[view];
  return (
    <ErrorBoundary
      key={`${view}:${entry.id}`}
      fallback={<Broken />}
      onError={(error) => reportFault("page_broken", error)}
    >
      <Suspense fallback={<Reading />}>
        <One id={entry.id} />
      </Suspense>
    </ErrorBoundary>
  );
}

function Reading() {
  const t = useTranslations("find.opened");
  return (
    <Panel title={t("title")} {...usePanelWay()}>
      <PanelSection>
        <Skeleton size="block" />
      </PanelSection>
    </Panel>
  );
}

/** 그리다 멈춘 판. 새 판의 배포로 옛 코드가 없어졌을 때도 여기로 오니, 화면을 통째로 다시 받아요. */
function Broken() {
  const t = useTranslations("find.opened");
  const tWaiting = useTranslations("frame.waiting");
  return (
    <Panel title={t("title")} {...usePanelWay()}>
      <PanelSection>
        <Result
          failed
          title={tWaiting("failed")}
          action={
            <Button size="s" color="neutral" variant="weak" onPress={() => location.reload()}>
              {tWaiting("reload")}
            </Button>
          }
        />
      </PanelSection>
    </Panel>
  );
}
