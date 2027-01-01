"use client";

import { Result } from "@perfectory/ui";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { usePathname } from "next/navigation";
import { createContext, type ReactNode, use, useEffect, useState, useSyncExternalStore } from "react";

import { callAs, loadSession, type SessionInfo, signOut } from "../api/session";
import { type MenuItem, menuFor, under } from "../lib/routes";
import { Failed } from "./Failed";
import { Frame } from "./Frame";
import { SignedOut, SignIn } from "./Gate";

interface Signed {
  me: SessionInfo;
  /** Where this person starts: their first menu. */
  home: string;
}
const never = () => () => {};
const ConsoleContext = createContext<Signed | null>(null);

/** Who is signed in, and where they start. */
export function useConsole(): Signed {
  const signed = use(ConsoleContext);
  if (!signed) throw new Error("useConsole outside <Console>");
  return signed;
}

/** Every screen's frame, for whoever is signed in; `first` is who that was as the page was made. */
export function Console({ first, children }: { first: SessionInfo | null | undefined; children: ReactNode }) {
  const session = useQuery({
    queryKey: ["session"],
    queryFn: () => loadSession(),
    ...(first !== undefined && { initialData: first }),
    staleTime: Number.POSITIVE_INFINITY,
    // Once, as the session ends.
    refetchInterval: ({ state: { data } }) => (data ? (data.ends_in_seconds + 1) * 1000 : false),
    refetchIntervalInBackground: true,
    // Back from the window they signed in again in.
    refetchOnWindowFocus: "always",
  });
  const queries = useQueryClient();
  const pathname = usePathname();
  // Whose screens these are: they stay behind the notice when the session ends, for that person alone.
  const [held, setHeld] = useState<SessionInfo | null>(null);
  const now = session.data ?? null;
  if (now && now !== held && (!held || held.sub === now.sub)) setHeld(now);
  const another = Boolean(held && now && held.sub !== now.sub);
  useEffect(() => {
    if (another) window.location.reload();
  }, [another]);
  const { csrf } = held ?? {};
  useEffect(() => {
    if (!csrf) return;
    callAs(csrf);
    // What was refused while signed out is asked again.
    void queries.refetchQueries({ type: "active", predicate: (query) => query.state.status === "error" });
  }, [csrf, queries]);

  // The server makes the frame alone: the policy (proxy.ts) lets no `style` written in a page through, and the parts hide
  // what only a screen reader reads with one.
  const here = useSyncExternalStore(never, () => true, () => false);

  if (session.isPending || another) return <Result title="불러오는 중입니다" />;
  if (session.isError && !held)
    return <Failed title="서버에 연결하지 못했습니다" why="인터넷 연결을 확인하고 다시 시도하세요." again={() => void session.refetch()} />;
  if (!held) return <SignIn />;

  return (
    <>
      {!now && <SignedOut />}
      <div hidden={!now}>
        <Screens me={held} menu={menuFor(held.can)} pathname={pathname}>
          {here && children}
        </Screens>
      </div>
    </>
  );
}

function Screens({ me, menu, pathname, children }: { me: SessionInfo; menu: MenuItem[]; pathname: string; children: ReactNode }) {
  return (
    <Frame
      menu={menu.map((item) => ({ ...item, current: under(item, pathname) }))}
      who={me.name || me.email}
      onSignOut={async () => {
        window.location.href = await signOut(me);
      }}
    >
      <ConsoleContext value={{ me, home: menu[0]?.href ?? "/complexes" }}>{children}</ConsoleContext>
    </Frame>
  );
}
