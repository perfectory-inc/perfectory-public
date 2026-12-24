import { useEffect, useEffectEvent } from "react";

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
