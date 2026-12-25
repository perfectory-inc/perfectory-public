/**
 * 가입, 본인인증, 약관 동의: 약관은 필요한 행동을 할 때 그 행동의 판만 물어요. 가입의 필수 판이 중대하게 바뀌면 다음
 * 로그인 때, 다른 행동의 판은 그 행동을 할 때 서비스가 `consent_required` 로 거절하고 화면이 그 자리에서 물어요.
 */

import { type PlatformClient, PlatformError } from "@perfectory/platform";
import {
  actionConsentTerms,
  type ConsentAction,
  type ConsentTerms,
  comeBack as comeBackCall,
  consent,
  consents,
  consentTerms,
  type MyStanding,
  myActionConsentTerms,
  myStanding,
  recordIdentityVerification,
  signUp as signUpCall,
  startIdentityVerification,
} from "@perfectory/platform/member";
import { queryOptions } from "@tanstack/react-query";
import { verifyIdentity } from "@/lib/members/identity";
import { ROUTES } from "@/lib/routes";

const MEMBERSHIP = { path: { action: "membership" } } as const;

/** 이 로그인의 지금과, 가입의 판 가운데 답할 것: 회원이면 아직 동의하지 않은 판, 아니면 가입이 묻는 지금의 판. */
export type Membership = MyStanding & { readonly terms: ConsentAction };

/** 고른 것 가운데 이 행동이 물은 판의 번호. */
export const chosenOf = (terms: ConsentAction, on: ReadonlySet<string>): string[] =>
  [...terms.required, ...terms.offered].map((each) => each.terms_id).filter((id) => on.has(id));

/** 서버 화면은 `client`(`memberClient()`)를 주고, 브라우저는 주지 않아요. */
export async function readMembership(client?: PlatformClient): Promise<Membership> {
  const by = client ? { client } : {};
  const { data: standing } = await myStanding(by);
  const joined = standing.state === "member" || standing.state === "suspended";
  const { data: terms } = await (joined ? myActionConsentTerms : actionConsentTerms)({
    ...by,
    ...MEMBERSHIP,
  });
  return { ...standing, terms };
}

/**
 * 로그인한 사람이 먼저 답할 화면, 없으면 null. 한 사람은 한 회원이라 옛 공짱에서 CI 없이 온 회원은 한 번 본인인증하고,
 * 약관은 가입의 필수 판만 여기서 물어요. 정지된 회원에게는 아무것도 묻지 않아요.
 */
export function firstToAnswer(membership: Membership): string | null {
  if (membership.state === "none") return ROUTES.signUp;
  if (membership.state === "left") return ROUTES.comeBack;
  if (membership.state === "suspended") return null;
  if (!membership.identity_verified) return ROUTES.identity;
  return membership.terms.required.length > 0 ? ROUTES.consents : null;
}

/** `linked`: 본인인증한 사람이 이미 회원이라 이 로그인이 그 회원에 붙었어요. 다시 로그인해야 해요. */
export type Joined = "joined" | "linked";

async function joined(call: Promise<unknown>): Promise<Joined> {
  try {
    await call;
    return "joined";
  } catch (error) {
    if (!(error instanceof PlatformError)) throw error;
    if (error.code === "linked") return "linked";
    // 답을 받지 못해 다시 누른 가입이에요.
    if (error.code === "already_member") return "joined";
    throw error;
  }
}

/** 고른 판과 본인인증으로 가입해요. 그사이 판이 바뀌었으면 `consent_required`·`consent_not_current` 로 거절돼요: 판을 다시 읽어 물어요. */
export const signUp = (chosen: readonly string[], identity_token: string): Promise<Joined> =>
  joined(signUpCall({ body: { kind: "person", consents: [...chosen], identity_token } }));

/** 본인인증이 없거나 이름·번호가 바뀐 회원이 본인인증해요. */
export const recordIdentity = (identity_token: string): Promise<Joined> =>
  joined(recordIdentityVerification({ body: { identity_token } }));

/** 탈퇴한 회원이 본인인증하고 돌아와요. */
export const comeBack = (identity_token: string): Promise<Joined> =>
  joined(comeBackCall({ body: { identity_token } }));

/** 로그인한 사람의 본인인증 창을 열어요. 클릭 안에서 불러야 해요(`verifyIdentity`). */
export const verifyMe = (): Promise<string | null> =>
  verifyIdentity(async (return_url) => {
    const { data } = await startIdentityVerification({ body: { return_url } });
    return data;
  });

/** 동의 관리의 한 줄. `leaveOnly` 는 탈퇴로만 끝나는 판이에요. */
export type MyTerms = {
  readonly version: ConsentTerms;
  readonly given: boolean;
  readonly leaveOnly: boolean;
};

async function readMyTerms(): Promise<MyTerms[]> {
  const [versions, answers, membership] = await Promise.all([
    consentTerms(),
    consents(),
    actionConsentTerms(MEMBERSHIP),
  ]);
  const latestFirst = answers.data.toSorted((a, b) => Date.parse(b.at) - Date.parse(a.at));
  return versions.data.map((version) => ({
    version,
    given: latestFirst.find(({ kind }) => kind === version.kind)?.given ?? false,
    leaveOnly: membership.data.required.some(({ kind }) => kind === version.kind),
  }));
}

/** 동의 관리: 지금의 판마다 회원의 지금 답. */
export const myTermsOptions = () =>
  queryOptions({ queryKey: ["member", "my-terms"], queryFn: readMyTerms });

/** 판마다 동의(true) 또는 철회(false). */
export async function answerTerms(
  answers: readonly { readonly terms_id: string; readonly given: boolean }[],
): Promise<void> {
  for (const answer of answers) await consent({ body: answer });
}

/**
 * 동의가 남아 거절된 요청이면 `action` 의 남은 판을 `ask` 로 물어요. 회원이 동의하면(`ask` 가 동의를 남기고 true) 같은
 * 요청을 한 번 다시 보내고, 닫거나 거부하면 처음 거절을 그대로 던져요.
 */
export async function withConsent<T>(
  action: string,
  request: () => Promise<T>,
  ask: (terms: ConsentAction) => Promise<boolean>,
): Promise<T> {
  try {
    return await request();
  } catch (error) {
    if (!(error instanceof PlatformError) || error.code !== "consent_required") throw error;
    const { data: terms } = await myActionConsentTerms({ path: { action } });
    if (!(await ask(terms))) throw error;
    return request();
  }
}
