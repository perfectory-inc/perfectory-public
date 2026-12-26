/** 로그인할 이메일과 비밀번호 정하기: 본인인증한 사람이 자기 것을 정해요. 가입, 아이디 찾기, 비밀번호 다시 정하기가 같은 길이에요. */

import ky from "ky";
import type { components } from "@/lib/api/foundation-member.generated";
import type { Started } from "@/lib/members/identity";
import { API } from "@/lib/routes";
import { forgetWritten } from "./log-out";

/** 본인인증한 사람의 이메일(없으면 null)과, 둘을 정할 때 내는 증거. */
export type Account = components["schemas"]["Account"];

/** 본인인증을 시작해요. 끝낼 수 있는 것은 이 브라우저뿐이에요. */
export const startAccountIdentity = (return_url: string): Promise<Started> =>
  ky.post(API.auth.identity, { json: { return_url } }).json<Started>();

/** 본인인증한 사람의 계정을 찾아요. `consents` 를 내면 회원이 아닌 사람은 가입해요. */
export const findAccount = (
  identity_token: string,
  consents?: readonly string[],
): Promise<Account> =>
  ky.post(API.auth.identityFinish, { json: { identity_token, consents } }).json<Account>();

/** 로그인할 이메일과 비밀번호를 정해요. 앞서 들어와 있던 기기는 모두 로그아웃돼요. */
export async function setSignIn(proof: string, email: string, password: string): Promise<void> {
  await ky.post(API.auth.passwordNew, { json: { proof, email, password } });
}

/** 탈퇴하고 모든 기기에서 로그아웃해요. 로그인 서버에서도 로그아웃할 주소를 돌려줘요. */
export const leave = (): Promise<string> => endedAt(API.auth.withdraw);

/** 모든 기기에서 로그아웃해요. */
export const signOutEverywhere = (): Promise<string> => endedAt(API.auth.logoutEverywhere);

async function endedAt(path: string): Promise<string> {
  const { url } = await ky.post(path).json<{ url: string }>();
  forgetWritten();
  return url;
}
