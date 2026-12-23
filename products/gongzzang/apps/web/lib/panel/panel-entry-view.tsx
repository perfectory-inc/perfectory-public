// apps/web/lib/panel/panel-entry-view.tsx
"use client";

import { LoadFailed, QueryState, Skeleton } from "@gongzzang/ui";
import { ErrorBoundary } from "@suspensive/react";
import { useQuery } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { createElement } from "react";
import { PanelCard } from "./panel-card";
import { getKindDefinition, getView } from "./registry";
import type { PanelStackEntry } from "./types";
import { usePanelStack } from "./use-panel-stack";

/**
 * One entry of the stack: its read, the read's states, and its registered component. A component that throws while it
 * renders is caught here (`ErrorBoundary`), so one broken panel does not take the map with it.
 */
export function PanelEntryView({
  entry,
  isTop = true,
}: {
  entry: PanelStackEntry;
  isTop?: boolean;
}) {
  const t = useTranslations("panel");
  const tKind = useTranslations("panels");
  const def = getKindDefinition(entry.kind);
  const viewDef = getView(entry.kind, entry.view);
  const { pop } = usePanelStack();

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

  if (!def || !viewDef) {
    return <p className="p-6 text-center text-body-sm text-muted">{t("unknown")}</p>;
  }

  // Keyed on the entry rather than branched on it. The ternary this replaces labelled every
  // non-parcel kind "매물" and every parcel view that was not summary/buildings "이 필지의 매물",
  // so adding a kind or a view silently mislabelled the panel. `panel.labels.<kind>.<view>` has one
  // entry per pair in `KINDS`, and a test proves none is missing.
  const viewLabel = t(`labels.${entry.kind}.${entry.view}` as never);

  const failed = tKind(`${entry.kind}.errors.loadFailed`);

  return (
    <PanelCard onClose={pop} closeOnEscape={isTop} ariaLabel={`${viewLabel}: ${entry.id}`}>
      <QueryState
        read={query}
        failed={failed}
        empty={tKind(`${entry.kind}.empty`)}
        loading={<PanelSkeleton />}
        className="p-6"
      >
        {(data) => (
          <ErrorBoundary
            fallback={({ reset }) => (
              <LoadFailed
                what={failed}
                error={null}
                retry={() => {
                  reset();
                  return query.refetch();
                }}
                className="p-6"
              />
            )}
          >
            {createElement(viewDef.component, { entry: entry as never, data })}
          </ErrorBoundary>
        )}
      </QueryState>
    </PanelCard>
  );
}

function PanelSkeleton() {
  return (
    <div className="flex flex-col gap-3">
      <Skeleton className="h-6 w-32" />
      <Skeleton className="h-4 w-64" />
      <Skeleton className="h-4 w-48" />
      <Skeleton className="h-32 w-full" />
    </div>
  );
}
