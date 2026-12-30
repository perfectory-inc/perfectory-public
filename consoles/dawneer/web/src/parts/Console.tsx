"use client";

import { Result } from "@perfectory/ui";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { usePathname } from "next/navigation";
import { createContext, type ReactNode, use, useEffect, useMemo, useState, useSyncExternalStore } from "react";

import { DawneerClient, loadSession, type SessionInfo, signOut } from "../api/client";
import { menuFor, type Right, RIGHTS, under } from "../lib/routes";
import { Failed } from "./Failed";
import { Frame } from "./Frame";
import { SignedOut, SignIn } from "./Gate";

interface Signed {
  client: DawneerClient;
  me: SessionInfo;
  /** Where this person starts: their first menu, once their menus are known. */
  home: string | undefined;
}
const never = () => () => {};
const ConsoleContext = createContext<Signed | null>(null);

/** Who is signed in, and their way to the platforms. */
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
  // biome-ignore lint/correctness/useExhaustiveDependencies: a session's CSRF value is its identity; the time it has left is not
  const client = useMemo(() => (held ? new DawneerClient(held) : null), [csrf]);
  useEffect(() => {
    // What was refused while signed out is asked again.
    if (csrf) void queries.refetchQueries({ type: "active", predicate: (query) => query.state.status === "error" });
  }, [csrf, queries]);

  const rights = useQuery({
    queryKey: ["rights", held?.sub],
    queryFn: async () => {
      const answers = await Promise.all(
        RIGHTS.map(async (right) => {
          const [resource = "", action = ""] = right.split("/");
          return client?.mayDo(resource, action);
        }),
      );
      return RIGHTS.filter((_, at) => answers[at]);
    },
    enabled: client !== null,
    staleTime: Number.POSITIVE_INFINITY,
  });
  // The server makes the frame alone: the policy (proxy.ts) lets no `style` written in a page through, and the parts hide
  // what only a screen reader reads with one.
  const here = useSyncExternalStore(never, () => true, () => false);
  // Unanswered, the menus stay: the screens behind them ask again and say why they do not open.
  const may = (right: Right) => rights.data?.includes(right) ?? true;

  if (session.isPending || another) return <Result title="불러오는 중입니다" />;
  if (session.isError && !held)
    return <Failed title="서버에 연결하지 못했습니다" why="인터넷 연결을 확인하고 다시 시도하세요." query={session} />;
  if (!held || !client) return <SignIn />;

  // The screen does not wait for the menus: only the console's own address does.
  const menu = rights.isPending ? undefined : menuFor(held.roles, may);
  return (
    <>
      {!now && <SignedOut />}
      <div hidden={!now}>
        <Frame
          menu={menu?.map((item) => ({ ...item, current: under(item, pathname) })) ?? []}
          who={held.name || held.email}
          onSignOut={async () => {
            window.location.href = await signOut(held);
          }}
        >
          <ConsoleContext value={{ client, me: held, home: menu && (menu[0]?.href ?? "/complexes") }}>{here && children}</ConsoleContext>
        </Frame>
      </div>
    </>
  );
}
