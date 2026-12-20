/**
 * 중개사 인증: 회원 서비스가 이름과 자격증번호·등록번호로 중개사 명부에서 본인을 찾아 사무소 소속으로
 * 올려요. 소속이 곧 중개사예요(토큰 역할이 아니에요). 공짱 API 가 옮겨 줘요.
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

/** 자격증번호(`license`) 또는 사무소 등록번호(`registration`) 하나로 찾아요. */
export type BrokerageNumberKind = "license" | "registration";

/** `GET /me/brokerages` — 내가 속한 중개사무소. 비었으면 중개사가 아니에요. */
export async function fetchMyBrokerages(): Promise<BrokerageMembership[]> {
  const json = await apiProxyClient.myBrokerages.getJson<unknown>();
  return z.object({ brokerages: z.array(MembershipSchema) }).parse(json).brokerages;
}

/** `POST /me/brokerages` — 명부에서 찾으면 그 사무소의 소속이 돼요. 이미 소속이면 그대로. */
export async function claimBrokerage(
  name: string,
  kind: BrokerageNumberKind,
  number: string,
): Promise<BrokerageMembership> {
  const json = await apiProxyClient.brokerageClaim.postJson<unknown>({
    json: {
      name: name.trim(),
      license_no: kind === "license" ? number.trim() : null,
      registration_no: kind === "registration" ? number.trim() : null,
    },
  });
  return MembershipSchema.parse(json);
}

/** 공짱 API 가 거절한 사유(문제 응답의 `title`) — 명부에 없음, 질문이 틀림, 사무소가 아직 명부에 없음 등. */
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
