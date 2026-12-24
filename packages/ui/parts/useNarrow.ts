import { useSyncExternalStore } from "react";

/** 휴대폰의 모습이 되는 폭. `web/phone.css` 와 같다. */
export const NARROW = "(max-width: 1023px)";

const watch = (tell: () => void) => {
  const screen = matchMedia(NARROW);
  screen.addEventListener("change", tell);
  return () => screen.removeEventListener("change", tell);
};

/** 모습이 아니라 하는 일이 달라질 때만 쓴다. 모습은 `web/phone.css` 가 정한다. */
export const useNarrow = () =>
  useSyncExternalStore(
    watch,
    () => matchMedia(NARROW).matches,
    () => false,
  );
