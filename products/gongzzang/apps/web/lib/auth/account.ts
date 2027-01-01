/** 로그인할 이메일과 비밀번호 정하기: 본인인증한 사람이 자기 것을 정해요. 가입, 아이디 찾기, 비밀번호 다시 정하기가 같은 길이에요. */

import type { Account } from "@perfectory/platform/member";
import ky from "ky";
import type { Started } from "@/lib/members/identity";
import { API } from "@/lib/routes";
import { forgetWritten } from "./log-out";

/** 서버가 답할 때까지 기다려요. 먼저 그만두면 이미 된 탈퇴를 안 됐다고 말해요. 서버는 제 시간 안에 꼭 답해요. */
const web = ky.extend({ timeout: false });

/** 본인인증을 시작해요. 끝낼 수 있는 것은 이 브라우저뿐이에요. */
export const startAccountIdentity = (return_url: string): Promise<Started> =>
  web.post(API.auth.identity, { json: { return_url } }).json<Started>();

/** 가입하는 사람의 본인인증을 시작해요. */
export const startSignUpIdentity = (return_url: string): Promise<Started> =>
  web.post(API.auth.signUpIdentity, { json: { return_url } }).json<Started>();

/** 본인인증한 사람의 계정을 찾아요. `consents` 를 내면 회원이 아닌 사람은 가입해요. */
export const findAccount = (
  identity_token: string,
  consents?: readonly string[],
): Promise<Account> =>
  web
    .post(consents ? API.auth.signUpIdentityFinish : API.auth.identityFinish, {
      json: { identity_token, consents },
    })
    .json<Account>();

/** 로그인할 이메일과 비밀번호를 정해요. 앞서 들어와 있던 기기는 모두 로그아웃돼요. */
export async function setSignIn(proof: string, email: string, password: string): Promise<void> {
  await web.post(API.auth.passwordNew, { json: { proof, email, password } });
}

/** 탈퇴하고 모든 기기에서 로그아웃해요. 로그인 서버에서도 로그아웃할 주소를 돌려줘요. */
export const leave = (): Promise<string> => endedAt(API.auth.withdraw);

/** 모든 기기에서 로그아웃해요. */
export const signOutEverywhere = (): Promise<string> => endedAt(API.auth.logoutEverywhere);

/** 내가 로그인해 있는 브라우저 하나. */
export interface SignedInBrowser {
  readonly id: string;
  /** `Windows`, `Android` 처럼 브라우저가 스스로 말한 이름. 말하지 않았으면 null 이에요. */
  readonly system: string | null;
  /** `Chrome`, `Mobile Safari` 처럼. */
  readonly browser: string | null;
  readonly signed_in_at: string;
  /** 마지막으로 쓴 때. 5분쯤 늦을 수 있어요. */
  readonly used_at: string;
  /** 지금 이 브라우저. */
  readonly here: boolean;
}

async function endedAt(path: string): Promise<string> {
  const { url } = await web.post(path).json<{ url: string }>();
  forgetWritten();
  return url;
}
