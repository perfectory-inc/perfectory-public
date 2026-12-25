/**
 * 중개사무소와 사업자: 신청하고, 소속으로 들어가고, 대표가 사람을 부르고 직위를 정해요. 소속이 곧 매물을 올릴 자격이에요
 * (토큰 역할이 아니에요). 규칙은 플랫폼의 회원 서비스가 정하고 공짱은 회원의 토큰으로 옮기기만 해요.
 */

import { isHTTPError } from "ky";
import { api } from "@/lib/api";
import { API_PROXY_CLIENT_OPERATIONS, apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import type { components } from "@/lib/api/foundation-member.generated";
import { PAPER_STATEMENT, type StaffRole, shrink } from "@/lib/data/business";
import { withoutHeic } from "@/lib/media/heic";

export * from "@/lib/data/business";

type Schemas = components["schemas"];
export type OrganizationKind = Schemas["OrganizationKind"];
export type Membership = Schemas["Membership"];
export type OrganizationMember = Schemas["OrganizationMember"];
export type Claim = Schemas["Claim"];
export type MyDocument = Schemas["MyDocument"];
export type CertificateReading = Schemas["CertificateReading"];
export type DocumentKind = Schemas["DocumentKind"];

/** 이 키를 무효로 하면 소속과 신청이 모두 다시 읽혀요. */
export const ORGANIZATIONS_QUERY_KEY = ["organizations"] as const;
export const MEMBERSHIPS_QUERY_KEY = [...ORGANIZATIONS_QUERY_KEY, "memberships"] as const;
export const STANDING_QUERY_KEY = [...ORGANIZATIONS_QUERY_KEY, "standing"] as const;

/** 신청 하나가 끝날 때까지 기다리는 시간: 국세청에 새 대표와 앞 대표를 차례로 물어요(플랫폼의 한도 25초보다 길게). */
const CLAIM_TIMEOUT_MS = 30_000;

/** 나의 지금 소속. 비었으면 매물을 올릴 수 없어요. */
export async function fetchMyMemberships(): Promise<Membership[]> {
  return apiProxyClient.myMemberships.getJson<Membership[]>();
}

/** 나의 소속과 최근 신청(새것부터). */
export async function fetchMyStanding(): Promise<{ memberships: Membership[]; claims: Claim[] }> {
  const [memberships, claims] = await Promise.all([
    fetchMyMemberships(),
    apiProxyClient.myClaims.getJson<Claim[]>(),
  ]);
  return { memberships, claims };
}

/** 신청해요. 받지 않은 신청도 답이에요(`refused` 와 다음에 할 일). */
export async function claim(claimed: Schemas["NewClaim"]): Promise<Claim> {
  return apiProxyClient.organizationClaim.postJson<Claim>({
    json: claimed,
    timeout: CLAIM_TIMEOUT_MS,
  });
}

/** 맞지 않았던 위임장이나 인감증명서만 바꿔 다시 내요. */
export async function replacePapers(
  claimId: string,
  papers: Schemas["ReplacedPapers"],
): Promise<Claim> {
  return apiProxyClient.claimPapers.postJson<Claim>({ claim_id: claimId }, { json: papers });
}

/** 사무소의 지금 초대 코드, 또는 다시 만든 코드(옛 코드는 바로 끝나요). 대표만 봐요. */
export async function fetchInvite(
  organizationId: string,
  remake = false,
): Promise<Schemas["Invite"]> {
  const params = { organization_id: organizationId };
  return remake
    ? apiProxyClient.organizationInviteRemake.postJson(params)
    : apiProxyClient.organizationInvite.getJson(params);
}

/** 코드가 부르는 사무소. 모르거나 끝난 코드(422)는 `null`. */
export async function fetchInvitedTo(code: string): Promise<Schemas["InvitedTo"] | null> {
  try {
    return await apiProxyClient.invitedTo.getJson<Schemas["InvitedTo"]>({ code });
  } catch (error) {
    if (isHTTPError(error) && error.response.status === 422) return null;
    throw error;
  }
}

/** 본인인증한 이름으로 합류해요. 이미 소속이면 그대로. */
export async function joinByInvite(code: string, name: string): Promise<Membership> {
  return apiProxyClient.inviteJoin.postJson<Membership>({ code }, { json: { name: name.trim() } });
}

/** 대표가 보는, 함께하는 사람들. */
export async function fetchOrganizationMembers(
  organizationId: string,
): Promise<OrganizationMember[]> {
  return apiProxyClient.organizationMembers.getJson<OrganizationMember[]>({
    organization_id: organizationId,
  });
}

/** 대표가 직위를 정해요. 명부와 달라도 돼요. */
export async function setMemberRole(
  organizationId: string,
  memberId: string,
  role: StaffRole,
): Promise<void> {
  await apiProxyClient.memberRole.patch(
    { organization_id: organizationId, member_id: memberId },
    { json: { role } },
  );
}

/** 소속을 끝내요: 자기 것이면 나가기, 대표가 남의 것을 끝내면 내보내기. */
export async function endMembership(organizationId: string, memberId: string): Promise<void> {
  await apiProxyClient.memberEnd.delete({ organization_id: organizationId, member_id: memberId });
}

/** 서류를 올려요. 읽기는 뒤에서 하니 `fetchDocument` 로 다시 물어요. `listingId` 를 주면 그 내 매물에 붙고, `stated` 는 회원이 확인했다는 뜻이에요. */
export async function uploadDocument(
  kind: DocumentKind,
  file: File,
  { listingId, stated }: { listingId?: string | undefined; stated?: boolean | undefined } = {},
): Promise<MyDocument> {
  const body = await shrink(await withoutHeic(file));
  // The generated client sends JSON only; the bytes go to the same path as they are.
  return api
    .post(API_PROXY_CLIENT_OPERATIONS.documentUpload.targetPath, {
      searchParams: {
        kind,
        ...(listingId && { listing_id: listingId }),
        ...(stated && { statement: PAPER_STATEMENT }),
      },
      headers: { "content-type": body.type },
      body,
      timeout: CLAIM_TIMEOUT_MS,
    })
    .json<MyDocument>();
}

/** 내가 올린 서류 하나. */
export async function fetchDocument(documentId: string): Promise<MyDocument> {
  return apiProxyClient.myDocument.getJson<MyDocument>({ document_id: documentId });
}
