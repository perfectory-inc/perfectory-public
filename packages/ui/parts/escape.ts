import { useEffect, useEffectEvent } from "react";

/** 휴대폰의 뒤로 가기를 받는 브라우저의 표준. 타입스크립트가 아직 모른다. */
declare class CloseWatcher extends EventTarget {
  destroy(): void;
}

const layers: symbol[] = [];

/** Esc 는 맨 위에 열린 것 하나만 닫는다. 초점이 어디에 있든 듣고, 안에서 이미 쓴 Esc 는 넘어간다. */
export function useEscape(open: boolean, close: (() => void) | undefined) {
  const closes = close !== undefined;
  const run = useEffectEvent(() => close?.());
  useEffect(() => {
    if (!open || !closes) return;
    const layer = Symbol();
    layers.push(layer);
    const listen = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) return;
      if (layers.at(-1) === layer) run();
    };
    addEventListener("keydown", listen);
    return () => {
      removeEventListener("keydown", listen);
      layers.splice(layers.indexOf(layer), 1);
    };
  }, [open, closes]);
}

/** 휴대폰의 뒤로 가기가 맨 위에 열린 것부터 닫는다. 브라우저가 해 준다: 못 하는 옛 브라우저에서는 앞 화면으로 간다. */
export function useBack(open: boolean, close: () => void) {
  const run = useEffectEvent(close);
  useEffect(() => {
    if (!open || !("CloseWatcher" in window)) return;
    const watcher = new CloseWatcher();
    watcher.addEventListener("close", () => run());
    return () => watcher.destroy();
  }, [open]);
}
