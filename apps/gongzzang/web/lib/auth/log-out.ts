"use client";

import { useEffect } from "react";
import { usePostPage } from "@/lib/http/post-page";
import { API } from "@/lib/routes";

/** 회원이 적던 것이 브라우저에 남는 이름은 모두 이렇게 시작해요. */
const WRITTEN = "gongzzang:";
/** 로그아웃한 때. 바뀌면 다른 창도 제 것을 지워요. */
const LOGGED_OUT = "gongzzang:logged-out";

function clear(storage: Storage): void {
  for (const name of Object.keys(storage)) {
    if (name.startsWith(WRITTEN)) storage.removeItem(name);
  }
}

/** 회원이 이 브라우저에 적던 것을 모두 지워요. 사무소의 컴퓨터는 여럿이 써요. */
export function forgetWritten(): void {
  clear(localStorage);
  clear(sessionStorage);
  localStorage.setItem(LOGGED_OUT, String(Date.now()));
  // `storage` 는 다른 창에만 들려요.
  window.dispatchEvent(new StorageEvent("storage", { key: LOGGED_OUT }));
}

/** 이 창이나 다른 창에서 로그아웃하면 `does` 를 해요, `signal` 까지. */
export function whenLoggedOut(does: () => void, signal: AbortSignal): void {
  window.addEventListener("storage", ({ key }) => key === LOGGED_OUT && does(), { signal });
}

/** 다른 창에서 로그아웃하면 이 창에 적던 것도 지워요. */
export function useForgetTogether(): void {
  useEffect(() => {
    const over = new AbortController();
    whenLoggedOut(() => clear(sessionStorage), over.signal);
    return () => over.abort();
  }, []);
}

/** 이 기기에서 로그아웃해요. `returnTo` 를 주면 다시 로그인한 뒤에 그리로 가요. */
export function useLogOut(): {
  readonly sending: boolean;
  readonly logOut: (returnTo?: string) => void;
} {
  const { sending, post } = usePostPage();
  return {
    sending,
    logOut: (returnTo) => {
      forgetWritten();
      post(API.auth.logout, returnTo ? { returnTo } : {});
    },
  };
}
