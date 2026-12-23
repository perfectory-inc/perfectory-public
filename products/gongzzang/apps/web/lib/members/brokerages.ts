/**
 * 중개사 인증: 회원 서비스가 본인인증 결과의 실명과 사무소 등록번호로 중개사 명부에서 대표를 찾아 소속으로
 * 올려요. 그 밖의 소속(소속 공인중개사·중개보조원)은 대표가 건넨 사무소 초대 링크(코드)로 바로 들어오고, 직위는
 * 대표가 정해요. 소속이 곧 중개사예요(토큰 역할이 아니에요). 공짱 API 가 옮겨 줘요.
 */

import { isHTTPError } from "ky";
import { z } from "zod";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import { ROUTES } from "@/lib/routes";

export const BROKERAGES_QUERY_KEY = ["brokerages"] as const;

export const BROKERAGE_ROLES = ["representative", "broker", "assistant"] as const;

const MembershipSchema = z.object({
  brokerage_id: z.string(),
  role: z.enum(BROKERAGE_ROLES),
  since: z.string(),
});

export type BrokerageMembership = z.infer<typeof MembershipSchema>;

const InviteSchema = z.object({
  brokerage_id: z.string(),
  code: z.string(),
  made_at: z.string(),
  expires_at: z.string(),
});

/** 사무소의 지금 초대 코드. 대표만 봐요. */
export type BrokerageInvite = z.infer<typeof InviteSchema>;

const InvitedSchema = z.object({
  brokerage_id: z.string(),
  office_name: z.string().nullable(),
});

/** 초대 코드가 부르는 사무소. 합류 전에 확인해요. */
export type InvitedBrokerage = z.infer<typeof InvitedSchema>;

export const STAFF_ROLES = ["broker", "assistant"] as const;

const OfficeMemberSchema = z.object({
  member_id: z.string(),
  role: z.enum(BROKERAGE_ROLES),
  since: z.string(),
  /** 가린 이메일(h***@g***.com). 회원 서비스가 실명을 남기지 않아 이름 대신 이것으로 알아봐요. */
  contact_hint: z.string().nullable(),
});

/** 대표가 보는 소속 인원 하나. */
export type OfficeMember = z.infer<typeof OfficeMemberSchema>;

/** `GET /me/brokerages` — 내가 속한 중개사무소. 비었으면 중개사가 아니에요. */
export async function fetchMyBrokerages(): Promise<BrokerageMembership[]> {
  const json = await apiProxyClient.myBrokerages.getJson<unknown>();
  return z.object({ brokerages: z.array(MembershipSchema) }).parse(json).brokerages;
}

/** `POST /me/brokerages` — 대표가 등록번호와 본인인증 결과 토큰으로 인증해요. 이미 소속이면 그대로. */
export async function claimBrokerage(
  registrationNo: string,
  identityToken: string,
): Promise<BrokerageMembership> {
  const json = await apiProxyClient.brokerageClaim.postJson<unknown>({
    json: { registration_no: registrationNo.trim(), identity_token: identityToken },
  });
  return MembershipSchema.parse(json);
}

/** `GET`·`POST /me/brokerages/{id}/invite` — 지금 초대 코드, 또는 다시 만든 코드(옛 코드는 바로 끝나요). */
export async function fetchBrokerageInvite(
  brokerageId: string,
  remake = false,
): Promise<BrokerageInvite> {
  const params = { brokerage_id: brokerageId };
  const json = remake
    ? await apiProxyClient.brokerageInviteRemake.postJson<unknown>(params)
    : await apiProxyClient.brokerageInvite.getJson<unknown>(params);
  return InviteSchema.parse(json);
}

/** 초대 링크: 이 주소를 열면 로그인·본인인증 뒤 사무소에 합류해요. */
export function inviteLink(origin: string, code: string): string {
  return `${origin}${ROUTES.invite(code)}`;
}

/** `GET /me/brokerage-invites/{code}` — 코드가 부르는 사무소. 모르거나 끝난 코드(422)는 `null`. */
export async function fetchInvitedBrokerage(code: string): Promise<InvitedBrokerage | null> {
  try {
    return InvitedSchema.parse(await apiProxyClient.invitedBrokerage.getJson<unknown>({ code }));
  } catch (error) {
    if (isHTTPError(error) && error.response.status === 422) return null;
    throw error;
  }
}

/** `POST /me/brokerage-invites/{code}/join` — 본인인증 결과 토큰으로 합류해요. 이미 소속이면 그대로. */
export async function joinBrokerage(
  code: string,
  identityToken: string,
): Promise<BrokerageMembership> {
  const json = await apiProxyClient.brokerageJoin.postJson<unknown>(
    { code },
    { json: { identity_token: identityToken } },
  );
  return MembershipSchema.parse(json);
}

/** `GET /me/brokerages/{id}/members` — 대표가 보는 지금 소속 인원(대표 먼저). */
export async function fetchOfficeMembers(brokerageId: string): Promise<OfficeMember[]> {
  const json = await apiProxyClient.officeMembers.getJson<unknown>({ brokerage_id: brokerageId });
  return z.object({ members: z.array(OfficeMemberSchema) }).parse(json).members;
}

/** `POST /me/brokerages/{id}/members/{member}` — 대표가 직위를 정해요. 명부와 달라도 돼요. */
export async function setOfficeMemberRole(
  brokerageId: string,
  memberId: string,
  role: (typeof STAFF_ROLES)[number],
): Promise<void> {
  await apiProxyClient.officeMemberRole.post(
    { brokerage_id: brokerageId, member_id: memberId },
    { json: { role } },
  );
}

/** `POST /me/brokerages/{id}/members/{member}/remove` — 대표가 소속 인원을 내보내요. */
export async function removeOfficeMember(brokerageId: string, memberId: string): Promise<void> {
  await apiProxyClient.officeMemberRemove.post({ brokerage_id: brokerageId, member_id: memberId });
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
