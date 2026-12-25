"use client";

import { SidePanel, useWideScreen } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { Breadcrumb } from "./breadcrumb";
import { PanelEntryView } from "./panel-entry-view";
import { usePanelStack } from "./use-panel-stack";

/** The stack in the address, in the one side panel: its last two entries beside each other on a wide screen, its last on a narrow one. */
export function PanelRenderer() {
  const wide = useWideScreen();
  const { stack, pop } = usePanelStack();
  const t = useTranslations("panel.labels");
  const top = stack.entries.at(-1);
  if (wide === null || !top) return null;

  const from = Math.max(0, stack.entries.length - (wide ? 2 : 1));
  return (
    <SidePanel
      wide={wide}
      name={t(`${top.kind}.${top.view}` as never)}
      showing={`${stack.entries.length}-${top.kind}-${top.id}-${top.view}`}
      path={<Breadcrumb stack={stack} greyedBeforeIndex={from} />}
      onClose={pop}
    >
      {/* One row of the panel's own height: an `auto` row grew to the content and clipped it. */}
      <div className="grid min-h-0 flex-1 auto-cols-[minmax(0,1fr)] grid-flow-col grid-rows-[minmax(0,1fr)] divide-x divide-hairline xl:auto-cols-[420px]">
        {stack.entries.slice(from).map((entry, i) => (
          <div
            // biome-ignore lint/suspicious/noArrayIndexKey: 같은 패널이 다른 깊이에 두 번 설 수 있어 내용만의 key 는 충돌한다 — 위치+내용 복합이 정체성이다.
            key={`${from + i}-${entry.kind}-${entry.id}-${entry.view}`}
            className="flex min-h-0 min-w-0 flex-col overflow-y-auto"
          >
            <PanelEntryView entry={entry} />
          </div>
        ))}
      </div>
    </SidePanel>
  );
}
