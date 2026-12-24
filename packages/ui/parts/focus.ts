import { type RefObject, useLayoutEffect } from "react";

/** 닫아서 초점이 갈 곳을 잃으면, 연 것으로 돌아간다. */
export function useReturnFocus(open: boolean, box: RefObject<HTMLElement | null>) {
  useLayoutEffect(() => {
    const part = box.current;
    if (!open || !part) return;
    const opener = document.activeElement;
    return () => {
      const now = document.activeElement;
      const lost = now === document.body || part.contains(now);
      if (!lost || !(opener instanceof HTMLElement)) return;
      // React 는 화면을 바꾸고 나서 초점을 바꾸기 전 자리로 되돌린다. 그다음에 옮긴다.
      queueMicrotask(() => opener.focus({ preventScroll: true }));
    };
  }, [open, box]);
}
