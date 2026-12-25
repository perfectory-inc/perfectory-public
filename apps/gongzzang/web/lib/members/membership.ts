/**
 * 가입과 약관 동의: 약관은 필요한 행동을 할 때 그 행동의 판만 물어요(회원 계약 x-member.consents). 가입은 필수 판에
 * 동의하고 선택 판(마케팅)은 따로 골라요. 가입의 필수 판이 중대하게 바뀌면 다음 로그인 때, 다른 행동의 판은 그 행동을
 * 할 때 서버가 `consent-required` 로 거절하고 화면이 그 자리에서 물어요. 약관 판과 동의 기록은 회원 서비스가 정본이고
 * 공짱 API 가 옮겨 줘요.
 */

import { isHTTPError } from "ky";
import { z } from "zod";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import { refusalOf } from "@/lib/api/refusal";
import { ROUTES } from "@/lib/routes";

export const TERMS_KINDS = [
  "terms_of_service",
  "privacy_policy",
  "third_party",
  "marketing",
] as const;

export type TermsKind = (typeof TERMS_KINDS)[number];

const RecipientSchema = z.object({
  recipient_id: z.string(),
  name: z.string(),
  purpose: z.string(),
  items: z.array(z.string()),
  retention: z.string(),
});

const TermsSchema = z.object({
  terms_id: z.string(),
  kind: z.enum(TERMS_KINDS),
  title: z.string(),
  effective_from: z.string(),
  major: z.boolean(),
  /** 본문(Markdown). */
  body: z.string(),
  recipients: z.array(RecipientSchema),
  refusal_right: z.string(),
  refusal_consequence: z.string(),
});

export type ConsentTerms = z.infer<typeof TermsSchema>;

/** 한 행동의 판(회원 계약 `ConsentAction`): 동의해야 하는 판과 같이 묻는 선택 판. `published` 가 false 면 닫혀 있어요. */
const ConsentActionSchema = z.object({
  action: z.string(),
  published: z.boolean(),
  required: z.array(TermsSchema),
  offered: z.array(TermsSchema),
  /** 지금 본인인증을 받을 수 있나. 답에 없으면 받을 수 있다고 봐요(못 받으면 시작할 때 서버가 거절해요). */
  identity_ready: z.boolean().default(true),
});

export type ConsentAction = z.infer<typeof ConsentActionSchema>;

export const parseConsentAction = (json: unknown): ConsentAction => ConsentActionSchema.parse(json);

const SuspensionSchema = z.object({
  /** 저절로 풀리는 때. 끝이 정해지지 않았으면 null. */
  until: z.string().nullable(),
  /** 어긴 약관의 항(회원 계약 `SuspensionRule`). */
  rule: z.string().nullable(),
});

export type Suspension = z.infer<typeof SuspensionSchema>;

const MembershipSchema = z.object({
  /** 가입 전, 회원, 정지된 회원, 탈퇴한 회원(회원 계약 `SignInState`). */
  state: z.enum(["none", "member", "suspended", "left"]),
  /** 본인인증을 가진 회원인가. 회원인데 false 면 옛 공짱에서 CI 없이 가져온 회원이라 한 번 본인인증해요. */
  identity_verified: z.boolean(),
  suspension: SuspensionSchema.nullable(),
  /** 탈퇴한 회원이 돌아올 수 있는 마지막 때. */
  may_return_until: z.string().nullable(),
  terms: ConsentActionSchema,
});

/** `terms` 는 회원이면 가입의 판 가운데 아직 동의하지 않은 판, 아니면 가입이 묻는 지금의 판. */
export type Membership = z.infer<typeof MembershipSchema>;

export function parseMembership(json: unknown): Membership {
  return MembershipSchema.parse(json);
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

/** 필수 판을 모두 골랐는지. */
export function requiredAllChosen(action: ConsentAction, chosen: ReadonlySet<string>): boolean {
  return action.required.every((version) => chosen.has(version.terms_id));
}

/** `GET /me/membership`. */
export async function fetchMembership(): Promise<Membership> {
  return parseMembership(await apiProxyClient.membership.getJson<unknown>());
}

/** 가입 결과. 본인인증의 사람이 이미 회원이면 이 로그인 수단을 그 회원에 붙여 `linked`(다시 로그인). */
export type SignUpResult =
  | { readonly kind: "joined" }
  | { readonly kind: "linked" }
  | { readonly kind: "consentRequired"; readonly terms: ConsentAction }
  | { readonly kind: "refused"; readonly message: string | null };

/** `POST /me/sign-up` — 동의한 판 id 와 본인인증 결과 토큰으로 가입해요. 고르지 않은 선택 판은 동의로 남지 않아요. */
export async function signUp(
  consents: readonly string[],
  identityToken: string,
): Promise<SignUpResult> {
  return answered(() =>
    apiProxyClient.signUp.post({ json: { consents, identity_token: identityToken } }),
  );
}

/**
 * `POST /me/identity` — 본인인증이 없는 회원(옛 공짱에서 CI 없이 가져온 회원)이 한 번 본인인증해요. 다른 회원이 그
 * 본인인증을 가졌으면 이 로그인 수단을 그 회원에 붙여 `linked`(다시 로그인)예요.
 */
export async function recordIdentity(identityToken: string): Promise<SignUpResult> {
  return answered(() =>
    apiProxyClient.identityRecord.post({ json: { identity_token: identityToken } }),
  );
}

/** `POST /me/return` — 탈퇴한 회원이 본인인증하고 돌아와요. 거절은 플랫폼의 `code` 로 던져요. */
export async function comeBack(identityToken: string): Promise<SignUpResult> {
  await apiProxyClient.comeBack.post({ json: { identity_token: identityToken } });
  return { kind: "joined" };
}

/** 가입·본인인증 기록의 답: 이어 붙였으면 그 종류, 그 밖의 거절은 공짱 API 의 사유. */
async function answered(call: () => Promise<unknown>): Promise<SignUpResult> {
  try {
    await call();
    return { kind: "joined" };
  } catch (error) {
    if (!isHTTPError(error)) throw error;
    const problem = problemOf(error);
    if (problem.type?.endsWith("/member-linked")) return { kind: "linked" };
    if (problem.terms) return { kind: "consentRequired", terms: problem.terms };
    return { kind: "refused", message: problem.title ?? null };
  }
}

/** `POST /me/consents` — 판마다 동의(true) 또는 철회(false). */
export async function answerConsents(
  answers: readonly { terms_id: string; given: boolean }[],
): Promise<void> {
  await apiProxyClient.consentsAnswer.post({ json: { answers } });
}

const ConsentsSchema = z.object({
  terms: z.array(TermsSchema),
  consents: z.array(
    z.object({
      terms_id: z.string(),
      kind: z.enum(TERMS_KINDS),
      given: z.boolean(),
      at: z.string(),
    }),
  ),
  /** 탈퇴로만 끝나는 종류. */
  required_kinds: z.array(z.enum(TERMS_KINDS)),
});

export type Consents = z.infer<typeof ConsentsSchema>;

/** `GET /me/consents` — 동의 관리: 지금의 판과 회원의 답. */
export async function fetchConsents(): Promise<Consents> {
  return ConsentsSchema.parse(await apiProxyClient.consents.getJson<unknown>());
}

/** 종류마다 회원의 지금 답: 그 종류에 가장 늦게 한 답이 동의인가. */
export function givenKinds(consents: Consents["consents"]): ReadonlySet<TermsKind> {
  const latest = new Map<TermsKind, { at: string; given: boolean }>();
  for (const consent of consents) {
    const seen = latest.get(consent.kind);
    if (!seen || seen.at < consent.at) latest.set(consent.kind, consent);
  }
  return new Set([...latest].filter(([, answer]) => answer.given).map(([kind]) => kind));
}

/**
 * 동의 게이트: 요청이 `consent-required`(403) 로 거절되면 남은 판을 `ask` 로 물어요. 회원이 동의하면(`ask` 가 동의를
 * 남기고 true) 같은 요청을 한 번 다시 보내고, 닫거나 거부하면 처음 거절을 그대로 던져요.
 */
export async function withConsent<T>(
  request: () => Promise<T>,
  ask: (terms: ConsentAction) => Promise<boolean>,
): Promise<T> {
  try {
    return await request();
  } catch (error) {
    if (!isHTTPError(error) || error.response.status !== 403) throw error;
    const { terms } = problemOf(error);
    if (!terms || !(await ask(terms))) throw error;
    return request();
  }
}

function problemOf(error: unknown): { type?: string; title?: string; terms?: ConsentAction } {
  const { type, title, terms } = refusalOf(error);
  const action = ConsentActionSchema.safeParse(terms);
  return {
    ...(typeof type === "string" ? { type } : {}),
    ...(typeof title === "string" && title.length > 0 ? { title } : {}),
    ...(typeof type === "string" && type.endsWith("/consent-required") && action.success
      ? { terms: action.data }
      : {}),
  };
}
