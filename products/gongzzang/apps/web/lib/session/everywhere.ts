/** 한 사람을 모든 기기에서 로그아웃해요. server-only (BFF). */

import { NextResponse } from "next/server";
import { recordSignOut } from "@/lib/auth/sign-out";
import { FORGETS, type Member, members } from "./members";

/** 지금 이 사람을 모든 기기에서 로그아웃하고, 화면이 옮겨 갈 주소를 답해요. */
export async function signOutEverywhere({ cookie, session }: Member): Promise<Response> {
  const { location, cookies } = await members.end(cookie);
  await members.endAll(session.person);
  await recordSignOut(session.person);
  return NextResponse.json(
    { url: location ?? "/" },
    {
      headers: [
        ...Object.entries(FORGETS),
        ...cookies.map((each): [string, string] => ["Set-Cookie", each]),
      ],
    },
  );
}
