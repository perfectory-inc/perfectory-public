/**
 * 가입과 약관 동의: 로그인했지만 회원이 아니면 지금의 약관에 동의하고 가입해요. 회원은 중대한 변경의 새 판이
 * 시행되면 다음 로그인 때 다시 답해요. 약관 판과 동의 기록은 회원 서비스가 정본이고 공짱 API 가 옮겨 줘요.
 */

import { isHTTPError } from "ky";
import { z } from "zod";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";

export const TERMS_KINDS = [
  "terms_of_service",
  "privacy_policy",
  "third_party",
  "marketing",
] as const;

export type TermsKind = (typeof TERMS_KINDS)[number];

/** 동의해야 가입하고 탈퇴로만 끝나는 종류. */
const REQUIRED_KINDS: ReadonlySet<TermsKind> = new Set(["terms_of_service", "privacy_policy"]);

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

const MembershipSchema = z.object({
  member: z.boolean(),
  /** 본인인증을 가진 회원인가. 회원인데 false 면 옛 공짱에서 CI 없이 가져온 회원이라 한 번 본인인증해요. */
  identity_verified: z.boolean(),
  terms: z.array(TermsSchema),
});

/** 회원이 아니면 `terms` 는 가입 때 답할 지금의 판 전부, 회원이면 아직 답하지 않은 판. */
export type Membership = z.infer<typeof MembershipSchema>;

export function parseMembership(json: unknown): Membership {
  return MembershipSchema.parse(json);
}

export function isRequired(kind: TermsKind): boolean {
  return REQUIRED_KINDS.has(kind);
}

/** 필수 판을 모두 골랐는지. */
export function requiredAllChosen(
  terms: readonly ConsentTerms[],
  chosen: ReadonlySet<string>,
): boolean {
  return terms.every((version) => !isRequired(version.kind) || chosen.has(version.terms_id));
}

/** `GET /me/membership`. */
export async function fetchMembership(): Promise<Membership> {
  return parseMembership(await apiProxyClient.membership.getJson<unknown>());
}

/**
 * 가입 결과. 본인인증의 사람이 이미 회원이면 이 로그인 수단을 그 회원에 붙여 `linked`(다시 로그인), 그 회원이
 * 탈퇴해 지우는 중이면 `leaving`.
 */
export type SignUpResult =
  | { readonly kind: "joined" }
  | { readonly kind: "linked" }
  | { readonly kind: "leaving" }
  | { readonly kind: "refused"; readonly message: string | null };

/** `POST /me/sign-up` — 고른 판 id 와 본인인증 결과 토큰으로 가입해요. 고르지 않은 선택 판은 거부로 남아요. */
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

/** 가입·본인인증 기록의 답: 이어 붙였거나 탈퇴 처리 중이면 그 종류, 그 밖의 거절은 공짱 API 의 사유. */
async function answered(call: () => Promise<unknown>): Promise<SignUpResult> {
  try {
    await call();
    return { kind: "joined" };
  } catch (error) {
    if (!isHTTPError(error)) throw error;
    const problem = await problemOf(error.response);
    if (problem.type?.endsWith("/member-linked")) return { kind: "linked" };
    if (problem.type?.endsWith("/member-leaving")) return { kind: "leaving" };
    return { kind: "refused", message: problem.title ?? null };
  }
}

/** `POST /me/consents` — 판마다 동의(true) 또는 거부(false). */
export async function answerConsents(
  answers: readonly { terms_id: string; given: boolean }[],
): Promise<void> {
  await apiProxyClient.consentsAnswer.post({ json: { answers } });
}

async function problemOf(response: Response): Promise<{ type?: string; title?: string }> {
  try {
    const body: unknown = await response.json();
    const { type, title } = (body ?? {}) as { type?: unknown; title?: unknown };
    return {
      ...(typeof type === "string" ? { type } : {}),
      ...(typeof title === "string" && title.length > 0 ? { title } : {}),
    };
  } catch {
    return {};
  }
}
