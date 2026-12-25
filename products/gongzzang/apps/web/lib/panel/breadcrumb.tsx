"use client";

import { useTranslations } from "next-intl";
import type { PanelStack, PanelStackEntry } from "./types";
import { usePanelStack } from "./use-panel-stack";

interface BreadcrumbProps {
  stack: PanelStack;
  /** Desktop sliding-window entries before this index are dimmed. */
  greyedBeforeIndex?: number;
}

interface BreadcrumbItemProps {
  entry: PanelStackEntry;
  index: number;
  isLast: boolean;
  isDimmed: boolean;
  label: string;
  onSelect: (depth: number) => void;
}

function BreadcrumbItem({ entry, index, isLast, isDimmed, label, onSelect }: BreadcrumbItemProps) {
  return (
    <span
      key={`${index}-${entry.kind}-${entry.id}-${entry.view}`}
      className="flex items-center gap-1"
    >
      {index > 0 ? <span className="text-muted">/</span> : null}
      <button
        type="button"
        onClick={() => onSelect(index + 1)}
        disabled={isLast}
        className={[
          "rounded px-1 hover:bg-surface-cream-strong",
          isDimmed ? "text-muted" : "text-ink",
          isLast ? "cursor-default font-semibold" : "cursor-pointer",
        ].join(" ")}
        aria-current={isLast ? "page" : undefined}
      >
        {label}
      </button>
    </span>
  );
}

export function Breadcrumb({ stack, greyedBeforeIndex = -1 }: BreadcrumbProps) {
  const t = useTranslations("panel");
  const tLabels = useTranslations("panel.labels");
  const { truncate } = usePanelStack();

  if (stack.entries.length === 0) return null;

  return (
    <nav aria-label={t("breadcrumb")} className="flex items-center gap-1 px-4 py-2 text-caption">
      {stack.entries.map((entry, index) => (
        <BreadcrumbItem
          // biome-ignore lint/suspicious/noArrayIndexKey: 같은 패널(kind·id·view)이 스택의 다른 깊이에 두 번 설 수 있고, 내용만으로는 key 가 충돌해 React 가 패널을 생략한다 — 위치+내용 복합이 이 목록의 정체성이다.
          key={`${index}-${entry.kind}-${entry.id}-${entry.view}`}
          entry={entry}
          index={index}
          isLast={index === stack.entries.length - 1}
          isDimmed={greyedBeforeIndex >= 0 && index < greyedBeforeIndex}
          label={tLabels(`${entry.kind}.${entry.view}` as never)}
          onSelect={truncate}
        />
      ))}
    </nav>
  );
}
