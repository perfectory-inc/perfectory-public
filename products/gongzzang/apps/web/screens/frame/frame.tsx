/** @jsxImportSource @perfectory/ui */
import { me } from "@perfectory/platform/member";
import type { Route } from "next";
import { headers } from "next/headers";
import { redirect } from "next/navigation";
import type { ReactNode } from "react";
import { firstToAnswer, readMembership } from "@/lib/data/membership";
import { env } from "@/lib/env";
import { memberClient } from "@/lib/platform/server";
import { ROUTES } from "@/lib/routes";
import { SignedInProvider } from "@/lib/session/signed-in";
import type { SessionData } from "@/lib/session/store";
import { HERE_HEADER, toAnswer } from "@/lib/url";
import { AppShell } from "./app-shell";
import { JoinFirst } from "./join-first";
import { MapKeyProvider } from "./map-board";
import { MemberProvider } from "./member";

/**
 * 앱의 틀. 로그인한 사람(`session`)은 먼저 답할 것이 있으면 그 화면으로 가고, 답하면 열려던 이 주소로 돌아와요. 막는 것은 서비스가 부를 때마다 하는 일이라,
 * 서비스가 답하지 않으면 끝낼 수도 없는 가입 화면 대신 하던 화면이 스스로 오류를 말해요.
 */
export async function Frame({
  session,
  children,
}: {
  readonly session: SessionData | null;
  readonly children: ReactNode;
}): Promise<React.ReactElement> {
  const client = session ? await memberClient() : null;
  const [membership, name] = client
    ? await Promise.all([
        readMembership(client).catch(() => null),
        me({ client }).then(
          ({ data }) => data.contact?.name ?? null,
          () => null,
        ),
      ])
    : [null, null];
  const first = membership && firstToAnswer(membership);
  if (first) {
    const here = (await headers()).get(HERE_HEADER) ?? ROUTES.listings.index;
    redirect(toAnswer(first, here) as Route);
  }
  return (
    <SignedInProvider signedIn={session !== null}>
      <MemberProvider membership={membership}>
        <MapKeyProvider value={env.NAVER_MAPS_CLIENT_ID}>
          <JoinFirst>
            <AppShell name={name}>{children}</AppShell>
          </JoinFirst>
        </MapKeyProvider>
      </MemberProvider>
    </SignedInProvider>
  );
}
