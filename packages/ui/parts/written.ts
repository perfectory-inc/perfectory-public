import { type RefObject, useLayoutEffect } from "react";

/**
 * 서버가 그린 칸에는 스크립트가 붙기 전에도 적을 수 있고 브라우저도 채운다. 그 글은 아무도 듣지 못해 다음에 그릴 때
 * 지워진다: 칸이 붙는 때 한 번 받아 둔다. `box` 는 칸이거나 칸을 담은 것이다.
 */
export function useWritten(
  box: RefObject<HTMLElement | null>,
  value: string,
  onChange: (written: string) => void,
) {
  // biome-ignore lint/correctness/useExhaustiveDependencies: 붙는 때 한 번.
  useLayoutEffect(() => {
    const at = box.current;
    const field = at?.matches("input, textarea") ? at : at?.querySelector("input, textarea");
    const written = (field as HTMLInputElement | null | undefined)?.value;
    if (written && written !== value) onChange(written);
  }, []);
}
