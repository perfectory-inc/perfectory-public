/**
 * 중개사 인증: 회원 서비스가 본인인증 결과의 실명과 사무소 등록번호로 중개사 명부에서 대표를 찾아 소속으로
 * 올려요. 대표가 아닌 소속은 신청만 남고 그 사무소 대표가 승인해야 들어가요. 소속이 곧 중개사예요(토큰 역할이
 * 아니에요). 공짱 API 가 옮겨 줘요.
 */

import { isHTTPError } from "ky";
import { z } from "zod";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";

export const BROKERAGES_QUERY_KEY = ["brokerages"] as const;

export const BROKERAGE_ROLES = ["representative", "broker", "assistant"] as const;

const MembershipSchema = z.object({
  brokerage_id: z.string(),
  role: z.enum(BROKERAGE_ROLES),
  since: z.string(),
});

export type BrokerageMembership = z.infer<typeof MembershipSchema>;

const RequestSchema = z.object({
  brokerage_id: z.string(),
  member_id: z.string(),
  role: z.enum(BROKERAGE_ROLES),
  requested_at: z.string(),
  /** 가린 이메일(h***@g***.com) — 신청 목록에만 있어요. */
  contact_hint: z.string().nullish(),
});

/** 대표 승인을 기다리는 신청. 이름 대신 가린 이메일만 있어요(회원 서비스가 실명을 남기지 않아요). */
export type BrokerageRequest = z.infer<typeof RequestSchema>;

/** 인증 결과: 대표면 바로 소속(`joined`), 그 밖의 소속은 대표 승인 대기(`requested`). */
export type BrokerageClaimResult =
  | { readonly kind: "joined"; readonly membership: BrokerageMembership }
  | { readonly kind: "requested"; readonly request: BrokerageRequest };

/** `GET /me/brokerages` — 내가 속한 중개사무소. 비었으면 중개사가 아니에요. */
export async function fetchMyBrokerages(): Promise<BrokerageMembership[]> {
  const json = await apiProxyClient.myBrokerages.getJson<unknown>();
  return z.object({ brokerages: z.array(MembershipSchema) }).parse(json).brokerages;
}

/** `POST /me/brokerages` — 등록번호와 본인인증 결과 토큰으로 인증해요. 이미 소속이면 그대로. */
export async function claimBrokerage(
  registrationNo: string,
  identityToken: string,
): Promise<BrokerageClaimResult> {
  const response = await apiProxyClient.brokerageClaim.post({
    json: { registration_no: registrationNo.trim(), identity_token: identityToken },
  });
  const json: unknown = await response.json();
  return response.status === 202
    ? { kind: "requested", request: RequestSchema.parse(json) }
    : { kind: "joined", membership: MembershipSchema.parse(json) };
}

/** `GET /me/brokerages/{id}/requests` — 내가 대표인 사무소에 들어오려는 신청, 오래된 것부터. */
export async function fetchBrokerageRequests(brokerageId: string): Promise<BrokerageRequest[]> {
  const json = await apiProxyClient.brokerageRequests.getJson<unknown>({
    brokerage_id: brokerageId,
  });
  return z.object({ requests: z.array(RequestSchema) }).parse(json).requests;
}

/** `POST /me/brokerages/{id}/requests/{member}` — 대표가 신청을 승인하거나 거절해요. */
export async function decideBrokerageRequest(
  brokerageId: string,
  memberId: string,
  approve: boolean,
): Promise<void> {
  await apiProxyClient.brokerageRequestDecision.post(
    { brokerage_id: brokerageId, member_id: memberId },
    { json: { approve } },
  );
}

/** 공짱 API 가 거절한 사유(문제 응답의 `title`) — 명부에 없음, 본인인증이 다름, 하루 시도 초과 등. */
export async function claimRefusal(error: unknown): Promise<string | null> {
  if (!isHTTPError(error)) return null;
  try {
    const body: unknown = await error.response.json();
    const title = (body as { title?: unknown } | null)?.title;
    return typeof title === "string" && title.length > 0 ? title : null;
  } catch {
    return null;
  }
}
