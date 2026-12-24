/** 내 정보: 플랫폼의 회원 서비스가 정본이고, 본인인증한 사람만 바꿔요. */

import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import type { components } from "@/lib/api/foundation-member.generated";
import { API } from "@/lib/routes";

type Schemas = components["schemas"];
export type MyContact = Pick<Schemas["Contact"], "name" | "phone" | "email">;

export const MY_CONTACT_KEY = ["members", "me", "contact"] as const;

const NO_CONTACT: MyContact = { name: null, phone: null, email: null };

/** `GET /members/me` 가운데 화면이 보여 주는 연락처. */
export async function fetchMyContact(): Promise<MyContact> {
  return (await apiProxyClient.myInfo.getJson<Schemas["Member"]>()).contact ?? NO_CONTACT;
}

/** 탈퇴하고 모든 기기에서 로그아웃해요. 로그인 서버에서도 로그아웃할 주소를 돌려줘요. */
export const leave = (): Promise<string> => endedAt(API.auth.withdraw);

/** 모든 기기에서 로그아웃해요. */
export const signOutEverywhere = (): Promise<string> => endedAt(API.auth.logoutEverywhere);

async function endedAt(path: string): Promise<string> {
  const response = await fetch(path, { method: "POST" });
  if (!response.ok) throw new Error(`${path} refused: ${response.status}`);
  const { url } = (await response.json()) as { url: string };
  return url;
}
