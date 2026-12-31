"use client";

import { createContext, useContext, useSyncExternalStore } from "react";

/** 휴대폰의 모습이 되는 폭. `web/phone.css` 와 같다. */
export const NARROW = "(max-width: 1023px)";

const Guess = createContext(false);
/** 서버가 요청을 보고 짐작한 폭. 브라우저는 서버가 그린 것을 이어받은 뒤 제 폭으로 다시 본다. 없으면 넓다고 여긴다. */
export const NarrowGuess = Guess.Provider;

const watch = (tell: () => void) => {
  const screen = matchMedia(NARROW);
  screen.addEventListener("change", tell);
  return () => screen.removeEventListener("change", tell);
};

/** 모습이 아니라 하는 일이 달라질 때만 쓴다. 모습은 `web/phone.css` 가 정한다. */
export const useNarrow = () => {
  const guess = useContext(Guess);
  return useSyncExternalStore(
    watch,
    () => matchMedia(NARROW).matches,
    () => guess,
  );
};
