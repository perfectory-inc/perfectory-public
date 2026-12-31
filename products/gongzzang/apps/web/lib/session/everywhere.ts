/** 한 사람을 모든 기기에서 로그아웃해요. server-only (BFF). */

import { NextResponse } from "next/server";
import { recordSignOut } from "@/lib/auth/sign-out";
import { type Member, members } from "./members";

/** 로그아웃의 답에 실어요. 브라우저가 보관하던 대화의 사진을 지워요: 사무소의 컴퓨터는 여럿이 써요. */
export const FORGETS = { "Clear-Site-Data": '"cache"' };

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
