/** 회원의 로그인 세션. server-only (BFF). */

import { type Opened, type Session, webSession } from "@perfectory/web-session";
import { cookies } from "next/headers";
import { cache } from "react";
import { env } from "@/lib/env";
import { siteOrigin } from "@/lib/site-origin";
import { getDb } from "./db";

export const members = webSession({
  origin: siteOrigin(),
  callbackPath: new URL(env.ZITADEL_REDIRECT_URI).pathname,
  issuer: env.ZITADEL_ISSUER,
  clientId: env.ZITADEL_CLIENT_ID,
  clientSecret: env.ZITADEL_CLIENT_SECRET,
  scope: [
    "profile",
    "email",
    "offline_access",
    // Zitadel's reserved scope picks the members' organization: its login policy, providers and registration.
    ...(env.ZITADEL_ORGANIZATION_ID
      ? [`urn:zitadel:iam:org:id:${env.ZITADEL_ORGANIZATION_ID}`]
      : []),
  ],
  audiences: env.ZITADEL_AUDIENCE.split(","),
  // Strict 이면 소셜 로그인을 마치고 온 첫 화면과 보낸 링크로 연 화면이 로그인하지 않은 것으로 보여요.
  sameSite: "Lax",
  lifetimeSeconds: 30 * 24 * 60 * 60,
  db: { query: (text, values) => getDb().query(text, values) },
});

/** 로그인한 회원 한 사람: 브라우저의 쿠키 값과 그 세션. */
export interface Member {
  readonly cookie: string;
  readonly session: Session;
}

/** 부른 사람. 로그인하지 않았으면 null, 세션이나 로그인 서버가 답하지 못해 지금은 누구인지 모르면 undefined 예요. */
export type Caller = Member | null | undefined;

/** 누구인지 몰라 지금은 답할 수 없어요. 세션은 그대로라 다시 하면 돼요. */
export class SessionUnavailable extends Error {}

function memberIn(cookie: string, opened: Opened): Caller {
  if (opened.state === "open") return { cookie, session: opened.session };
  return opened.state === "signed-out" ? null : undefined;
}

/** 이 쿠키의 회원. 토큰은 쓸 수 있는 것으로 새로 받아 와요. */
export async function memberOf(cookie: string | undefined): Promise<Caller> {
  return cookie ? memberIn(cookie, await members.open(cookie)) : null;
}

/** 서비스가 `member` 의 토큰을 거절했을 때: 새 토큰을 가진 같은 회원. */
export async function renewed({ cookie, session }: Member): Promise<Caller> {
  return memberIn(cookie, await members.open(cookie, session.accessToken));
}

/** 지금 화면을 연 사람. server component 가 부르고, 한 화면은 한 번만 읽어요. */
export const currentMember = cache(async () =>
  memberOf((await cookies()).get(members.cookieName)?.value),
);
