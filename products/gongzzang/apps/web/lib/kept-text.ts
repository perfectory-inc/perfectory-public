"use client";

import { useEffect, useState } from "react";

/**
 * 적던 글. 다른 화면에 다녀오거나 새로 고쳐도 이 창에 `name` 으로 남아요. 이름은 `gongzzang:` 으로 시작해야 로그아웃할 때
 * 지워져요(`forgetWritten`).
 */
export function useKeptText(name: `gongzzang:${string}`, start = "") {
  const [text, setText] = useState(() => sessionStorage.getItem(name) ?? start);
  useEffect(() => {
    try {
      if (text === start) sessionStorage.removeItem(name);
      else sessionStorage.setItem(name, text);
    } catch {
      // 창의 자리가 찼으면 남기지 못할 뿐, 적는 것은 이어져요.
    }
  }, [name, text, start]);
  return [text, setText] as const;
}
