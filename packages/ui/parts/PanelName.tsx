import { cls } from "../cls";

/** 판이 말하는 것 하나의 이름. 위로 굴러 나가면 판의 머리가 제목 대신 이 글을 보인다. */
export function PanelName({ children }: { children: string }) {
  return (
    <h2 data-panel-name className={cls("text", { typography: "title" })}>
      {children}
    </h2>
  );
}

/** 굴러 나간 이름. 아직 보이거나 이름이 없는 판이면 없다. */
export function passedName(panel: HTMLElement | null): string | undefined {
  const name = panel?.querySelector("[data-panel-name]");
  const edge = name?.closest(".scroll__box")?.getBoundingClientRect().top;
  if (!name || edge === undefined || name.getBoundingClientRect().bottom > edge) return undefined;
  return name.textContent || undefined;
}
