/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, Panel, PanelSection, Result, Skeleton } from "@perfectory/ui";
import { GivenReads, Read } from "@perfectory/ui/read";
import { ErrorBoundary } from "@suspensive/react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import {
  type ComponentType,
  createContext,
  lazy,
  memo,
  type ReactNode,
  Suspense,
  use,
  useContext,
  useDeferredValue,
  useEffect,
  useMemo,
} from "react";
import { useAside } from "@/lib/aside";
import { reportFault } from "@/lib/faults";
import { OF_PARCEL_PATTERN } from "@/lib/identity/patterns";
import { samePanel } from "@/lib/panel/codec";
import type { FirstRead, FirstReadOf } from "@/lib/panel/first-read";
import type { PanelStackEntry } from "@/lib/panel/types";
import { usePanelWay } from "@/lib/panel/use-panel-way";
import { type OfParcel, useParcel } from "@/lib/parcels/place";
import { ReadPanel } from "../frame/read-panel";
import { documentAhead } from "./parcel-ahead";

type View = {
  [One in PanelStackEntry as One["kind"]]: `${One["kind"]}.${One["view"]}`;
}[PanelStackEntry["kind"]];
type One = ComponentType<{ readonly id: string }>;

/** 판과, 그 판이 읽는 필지 사실들의 말. */
function told<Props extends object>(
  load: () => Promise<{ default: ComponentType<Props> }>,
): ComponentType<Props> {
  return lazy(async () => {
    const [{ default: Told }, { FactWords }] = await Promise.all([
      load(),
      import("@/features/parcel/fact-words"),
    ]);
    return {
      default: (props: Props) => (
        <FactWords>
          <Told {...props} />
        </FactWords>
      ),
    };
  });
}

/**
 * 땅의 판과, 그 땅의 건물이나 거기서 파는 물건의 판으로 들어가는 문. 지도, 찾기, 매물, 받은 링크가 모두 여기를 지나요.
 * 주소는 땅을 장소로도 번호로도 부르고, 판은 번호로 문서를 열어요. `land` 는 땅의 문서부터 보이는 판이에요.
 */
function ofParcel(
  load: () => Promise<{ default: ComponentType<OfParcel> }>,
  { land = false } = {},
): One {
  const Told = told(load);
  return function Door({ id }) {
    const t = useTranslations("find");
    const way = usePanelWay();
    const client = useQueryClient();
    const [, name = "", of] = OF_PARCEL_PATTERN.exec(id) ?? [];
    const { pnu, place } = useParcel(name);
    // 번호를 알면 장소는 판의 곁에 있는 것이고, 모르면 장소를 읽어야 열려요.
    const beside = useAside(pnu ? place : Read.waiting, "place");
    // 문서를 판의 코드와 나란히 물어요. 판이 물으면 코드가 다 와서 그려진 뒤예요.
    useEffect(() => {
      if (land && pnu) void documentAhead(client, pnu);
    }, [client, pnu]);
    const later = useDeferredValue(beside);
    // 판의 코드는 문 안에서 기다려요. 밖에서 기다리면 코드가 다 온 뒤에야 땅을 물어요. 장소의 답이 코드보다 먼저 와도
    // 판을 다시 그리지 않아요(`Opened` 의 `memo` 와 같은 까닭이에요): 답은 코드와 함께 넣어요.
    const panel = useMemo(
      () =>
        pnu && (
          <Suspense fallback={<Reading />}>
            <Told id={of ? `${pnu}-${of}` : pnu} place={later} />
          </Suspense>
        ),
      [pnu, of, later],
    );
    return (
      panel || (
        <ReadPanel
          title={t("opened.title")}
          way={way}
          read={place.map(() => null)}
          none={{ title: t("parcel.none"), what: t("parcel.noneWhat") }}
        >
          {() => null}
        </ReadPanel>
      )
    );
  };
}

/** 주소의 `?p=` 가 여는 판들. 연 것의 코드만 받아요. */
export const PANELS: Record<View, One> = {
  "parcel.summary": ofParcel(() => import("./parcel-panel"), { land: true }),
  "parcel.trades": ofParcel(() => import("./trades-panel"), { land: true }),
  "building.summary": ofParcel(() => import("./building-panel")),
  "sale.summary": ofParcel(() => import("./sale-panel")),
  "complex.summary": lazy(() => import("./complex-panel")),
  "town.summary": told(() => import("./town-panel")),
  "listing.summary": told(() => import("./listing-panel")),
  "report.summary": lazy(() => import("./report-panel")),
  "entrust.summary": lazy(() => import("../deals/entrust-panel")),
};

const First = createContext<FirstRead | null>(null);
/** 서버가 화면과 함께 읽어 보내는 것. 틀이 줘요. */
export const FirstReadProvider = First.Provider;

const isSame = (one: FirstReadOf, other: FirstReadOf) =>
  one === "list" || other === "list" ? one === other : samePanel(one, other);

/** 서버가 이것의 것을 읽고 있으면 그것을 기다렸다가, 이것이 읽기 전에 넣어요. */
export function Given({
  to,
  children,
}: {
  readonly to: FirstReadOf;
  readonly children: ReactNode;
}) {
  const first = useContext(First);
  return (
    <GivenReads state={first && isSame(first.of, to) ? use(first.state) : null}>
      {children}
    </GivenReads>
  );
}

/**
 * 주소가 연 판 하나. 겹쳐 열린 것 가운데 맨 위의 것이고, 뒤로 가면 그 아래 것이에요.
 *
 * `memo`: 서버가 그린 판은 그 코드가 올 때까지 그대로 보여요. 그 사이에 다시 그리면 그린 것을 버리고 회색 자리로 돌아가요.
 */
export const Opened = memo(function Opened({
  entry,
}: {
  readonly entry: PanelStackEntry;
}): React.ReactElement {
  const view = `${entry.kind}.${entry.view}` as View;
  const One = PANELS[view];
  return (
    <ErrorBoundary
      key={`${view}:${entry.id}`}
      fallback={<Broken />}
      onError={(error) => reportFault("page_broken", error)}
    >
      <Suspense fallback={<Reading />}>
        <Given to={entry}>
          <One id={entry.id} />
        </Given>
      </Suspense>
    </ErrorBoundary>
  );
});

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
