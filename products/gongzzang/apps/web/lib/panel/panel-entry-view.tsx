// apps/web/lib/panel/panel-entry-view.tsx
"use client";

import { ErrorBoundary } from "@suspensive/react";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { createElement, useEffect, useMemo, useRef, useState } from "react";
import { recordPanelDataReady } from "@/lib/rum";
import { PanelCard } from "./panel-card";
import { getKindDefinition, getView } from "./registry";
import { reportPanelOpened } from "./telemetry";
import type { PanelStackEntry } from "./types";
import { usePanelStack } from "./use-panel-stack";

/**
 * Panel-local @suspensive/react boundary. It catches *render-time* exceptions
 * from registry view components (a synchronous throw during render or a hook).
 * Async/fetch errors stay with TanStack Query (query.isLoadingError → state="error").
 *
 * On catch, `onError` stores the exception in the parent. The boundary's
 * ReactNode fallback is null; PanelCard then renders the registry errorComponent
 * through PanelEntryView's `state="error"` path.
 *
 * Spec rule § 9 #6 — error boundary per card. Closes T1 #6 gap.
 */
/**
 * 단일 entry 의 렌더링 — fetcher 호출 + 4-state shell + 컴포넌트 dispatch.
 * Spec rule § 9 #1 (registry SSOT), #6 (error boundary via PanelCard + @suspensive/react),
 * #8 (AbortController per slot — TanStack Query 가 자동), #17 (4-state).
 */
export function PanelEntryView({
  entry,
  depth,
  isTop = true,
}: {
  entry: PanelStackEntry;
  depth: number;
  isTop?: boolean;
}) {
  const t = useTranslations("panel");
  const def = getKindDefinition(entry.kind);
  const viewDef = getView(entry.kind, entry.view);
  const startedAt = useRef(performance.now());
  const { pop } = usePanelStack();
  const [renderError, setRenderError] = useState<Error | null>(null);

  // Spec rule § 9 #8 + Fix #3 (2026-05-11) — TanStack Query 가 제공하는 signal
  // 을 fetcher 에 forward. fetcher 가 ky/fetch 의 AbortSignal 받으면 panel
  // navigation 시 이전 fetch 자동 cancel (stale data + network 낭비 차단).
  const query = useQuery({
    queryKey: ["panel", entry.kind, entry.view, entry.id],
    queryFn: async ({ signal }) => {
      // biome-ignore lint/style/noNonNullAssertion: enabled gate guarantees viewDef defined
      return viewDef!.fetcher(entry.id, signal);
    },
    staleTime: viewDef?.staleTime ?? 5 * 60_000,
    enabled: Boolean(def && viewDef),
  });

  // Click to rendered data, per lane. A panel that opened on cached data measured
  // the cache, not the lane, so it is not reported.
  const cachedAtMount = useRef(query.data !== undefined);
  useEffect(() => {
    if (query.isSuccess && !cachedAtMount.current) {
      recordPanelDataReady(`${entry.kind}.${entry.view}`, performance.now() - startedAt.current);
    }
  }, [query.isSuccess, entry.kind, entry.view]);

  // Stable scalar deps — capture entry's discriminator scalars directly so
  // parent re-renders that produce a new `entry` object reference (URL
  // unchanged) do not re-fire telemetry. Reconstructing the entry at call
  // site is cheap and keeps biome's useExhaustiveDependencies satisfied.
  const { kind, id, view } = entry;
  useEffect(() => {
    if (query.isSuccess) {
      reportPanelOpened(
        { kind, id, view } as PanelStackEntry,
        depth,
        performance.now() - startedAt.current,
      );
    }
  }, [query.isSuccess, kind, id, view, depth]);

  // Spec rule § 13 — registered 안된 view import 자체가 컴파일 에러여야 하지만, runtime 의 안전망.
  const stateNarrowed = useMemo(() => {
    if (!def || !viewDef) return "error" as const;
    if (renderError) return "error" as const;
    if (query.isLoading) return "loading" as const;
    if (query.isLoadingError) return "error" as const;
    const data = query.data;
    if (data === null || (Array.isArray(data) && data.length === 0)) return "empty" as const;
    return "ok" as const;
  }, [def, viewDef, renderError, query.isLoading, query.isLoadingError, query.data]);

  if (!def || !viewDef) {
    return (
      <div className="p-6 text-center text-[var(--color-error)]">
        Unknown panel kind/view: {entry.kind}.{entry.view}
      </div>
    );
  }

  // Keyed on the entry rather than branched on it. The ternary this replaces labelled every
  // non-parcel kind "매물" and every parcel view that was not summary/buildings "이 필지의 매물",
  // so adding a kind or a view silently mislabelled the panel. `panel.labels.<kind>.<view>` has one
  // entry per pair in `KINDS`, and a test proves none is missing.
  const viewLabel = t(`labels.${entry.kind}.${entry.view}` as never);

  return (
    <PanelCard
      state={stateNarrowed}
      onClose={pop}
      closeOnEscape={isTop}
      ariaLabel={`${viewLabel}: ${entry.id}`}
      loading={createElement(def.loadingComponent, { entry: entry as never })}
      error={createElement(def.errorComponent, {
        entry: entry as never,
        error: renderError ?? query.error,
        retry: () => {
          setRenderError(null);
          void query.refetch();
        },
      })}
      empty={createElement(def.emptyComponent, { entry: entry as never })}
      authRequired={
        <div className="p-6 text-center text-[var(--color-muted)]">{t("authRequired")}</div>
      }
    >
      <ErrorBoundary
        onError={setRenderError}
        fallback={null /* PanelCard will swap to state="error" via stateNarrowed */}
      >
        {query.data !== undefined &&
          createElement(viewDef.component, {
            entry: entry as never,
            data: query.data,
          })}
      </ErrorBoundary>
    </PanelCard>
  );
}
