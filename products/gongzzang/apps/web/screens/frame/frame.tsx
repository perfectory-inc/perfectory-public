/** @jsxImportSource @perfectory/ui */
import { me, myMemberships } from "@perfectory/platform/member";
import type { Route } from "next";
import { headers } from "next/headers";
import { redirect } from "next/navigation";
import type { ReactNode } from "react";
import { firstToAnswer, readMembership } from "@/lib/data/membership";
import { env } from "@/lib/env";
import { firstRead } from "@/lib/panel/first-read";
import { memberClient } from "@/lib/platform/server";
import { ROUTES } from "@/lib/routes";
import type { Caller } from "@/lib/session/members";
import { SignedInProvider } from "@/lib/session/signed-in";
import { HERE_HEADER, toAnswer } from "@/lib/url";
import { FirstReadProvider } from "../find/opened";
import { AppShell } from "./app-shell";
import { JoinFirst } from "./join-first";
import { MapKeyProvider } from "./map-board";
import { MemberProvider } from "./member";

/**
 * 앱의 틀. 로그인한 사람(`session`)은 먼저 답할 것이 있으면 그 화면으로 가고, 답하면 열려던 이 주소로 돌아와요. 막는 것은 서비스가 부를 때마다 하는 일이라,
 * 서비스가 답하지 않거나 지금은 누구인지 모르면 끝낼 수도 없는 가입 화면 대신 하던 화면이 스스로 오류를 말해요.
 */
export async function Frame({
  session,
  children,
}: {
  readonly session: Caller;
  readonly children: ReactNode;
}): Promise<React.ReactElement> {
  const asked = await headers();
  const here = asked.get(HERE_HEADER) ?? ROUTES.listings.index;
  const opened = firstRead(here);
  const client = session ? await memberClient() : null;
  const [membership, name, belongings] = client
    ? await Promise.all([
        readMembership(client).catch(() => null),
        me({ client }).then(
          ({ data }) => data.contact?.name ?? null,
          () => null,
        ),
        myMemberships({ client }).then(
          ({ data }) => ({ data, updatedAt: Date.now() }),
          () => null,
        ),
      ])
    : [null, null, null];
  const first = membership && firstToAnswer(membership);
  if (first) redirect(toAnswer(first, here) as Route);
  const phone = /Mobi/.test(asked.get("user-agent") ?? "");
  return (
    <SignedInProvider signedIn={session !== null}>
      <MemberProvider membership={membership} belongings={belongings}>
        <MapKeyProvider value={env.NAVER_MAPS_CLIENT_ID}>
          <FirstReadProvider value={opened}>
            <JoinFirst>
              <AppShell name={name} phone={phone}>
                {children}
              </AppShell>
            </JoinFirst>
          </FirstReadProvider>
        </MapKeyProvider>
      </MemberProvider>
    </SignedInProvider>
  );
}
