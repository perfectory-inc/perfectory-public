import { useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";

import { type SessionInfo, sayActive } from "../api/client";
import { SAY_ACTIVE_EVERY_MS, WARN_SECONDS } from "../lib/idle";

const ACTS = ["pointerdown", "keydown", "wheel"] as const;

/** Tells the server of the person's acts and warns them before a session left unused ends. */
export function IdleSession({ session }: { session: SessionInfo }) {
  const queries = useQueryClient();
  const warned = session.ends_in_seconds <= WARN_SECONDS;
  useEffect(() => {
    let last = 0;
    const act = async () => {
      if (Date.now() - last < (warned ? 1000 : SAY_ACTIVE_EVERY_MS)) return;
      last = Date.now();
      await sayActive(session).catch(() => undefined);
      if (warned) await queries.invalidateQueries({ queryKey: ["session"] });
    };
    for (const kind of ACTS) window.addEventListener(kind, act, { passive: true });
    return () => {
      for (const kind of ACTS) window.removeEventListener(kind, act);
    };
  }, [session, warned, queries]);
  if (!warned) return null;
  return (
    <div role="alert" className="fixed inset-x-0 bottom-0 z-50 border-t border-amber-300 bg-amber-50 px-4 py-3 text-center text-sm text-amber-900">
      오래 쓰지 않아 2분 안에 로그아웃돼요. 계속 쓰려면 아무 곳이나 누르세요.
    </div>
  );
}

/** In place of the screens once the session ended; they stay as they were behind it for the same person's return. */
export function SignedOut() {
  return (
    <main role="alert" className="mx-auto mt-32 max-w-sm rounded-xl border border-slate-200 bg-white p-8 text-center shadow-sm">
      <h1 className="text-xl font-semibold">로그아웃됐어요</h1>
      <p className="mt-2 text-sm text-slate-600">30분 동안 쓰지 않으면 로그아웃돼요. 새 창에서 로그인하고 돌아오면 쓰던 내용이 그대로 있어요.</p>
      <a
        href="/auth/login"
        target="_blank"
        rel="noreferrer"
        className="mt-6 inline-block w-full rounded-lg bg-slate-900 px-4 py-2 text-white hover:bg-slate-700"
      >
        새 창에서 로그인
      </a>
    </main>
  );
}
