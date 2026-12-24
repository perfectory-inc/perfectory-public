/**
 * 중개사무소와 사업자: 신청하고, 소속으로 들어가고, 대표가 사람을 부르고 직위를 정해요. 소속이 곧 매물을 올릴 자격이에요
 * (토큰 역할이 아니에요). 규칙은 플랫폼의 회원 서비스가 정하고 공짱은 회원의 토큰으로 옮기기만 해요.
 */

import { isHTTPError } from "ky";
import { api } from "@/lib/api";
import { API_PROXY_CLIENT_OPERATIONS, apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import type { components, operations } from "@/lib/api/foundation-member.generated";
import { withoutHeic } from "@/lib/media/heic";
import { ROUTES } from "@/lib/routes";

type Schemas = components["schemas"];
export type OrganizationKind = Schemas["OrganizationKind"];
export type Organization = Schemas["Organization"];
export type Membership = Schemas["Membership"];
export type OrganizationMember = Schemas["OrganizationMember"];
export type Claim = Schemas["Claim"];
export type NewBusinessClaim = Schemas["NewBusinessClaim"];
export type MyDocument = Schemas["MyDocument"];
export type CertificateReading = Schemas["CertificateReading"];
export type DocumentKind = Schemas["DocumentKind"];

/** 대표가 줄 수 있는 직위. */
export const STAFF_ROLES = ["broker", "assistant"] as const;
export type StaffRole = (typeof STAFF_ROLES)[number];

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

/** 보여 줄 신청: 아직 끝나지 않은 것과 가장 새것. 인증된 뒤 그곳에서 나갔으면 그 신청은 보이지 않아요. */
export function claimsToShow(
  claims: readonly Claim[],
  memberships: readonly Membership[],
): Claim[] {
  return claims.filter(({ state, organization_id }, at) =>
    state === "joined"
      ? at === 0 &&
        memberships.some(({ organization }) => organization.organization_id === organization_id)
      : at === 0 || state !== "refused",
  );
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

/** 사업자 신청의 칸, 화면에 적힌 그대로. */
export interface BusinessValues {
  registration_number: string;
  trade_name: string;
  representative_name: string;
  opened_on: string;
  address: string;
  sector: string;
  item: string;
  corporate_registration_number: string;
}
export type BusinessField = keyof BusinessValues;

/** 읽은 값으로 채운 칸. 읽은 것이 없으면 모두 비어요. 업태와 종목은 국세청이 맞춰 보는 첫 줄만. */
export function valuesOf(reading: CertificateReading | null): BusinessValues {
  const [only, ...others] = reading?.representatives ?? [];
  return {
    registration_number: formatBusinessNo(reading?.registration_number ?? ""),
    trade_name: reading?.trade_name ?? "",
    // Of several, the applicant says which one they are.
    representative_name: others.length === 0 ? (only ?? "") : "",
    opened_on: reading?.opened_on ?? "",
    address: reading?.address ?? "",
    sector: reading?.sectors[0] ?? "",
    item: reading?.items[0] ?? "",
    corporate_registration_number:
      reading?.corporate_registration_number?.replace(/^(\d{6})(\d{7})$/, "$1-$2") ?? "",
  };
}

/** 비워 둘 수 있는 칸. */
const OPTIONAL: readonly BusinessField[] = ["sector", "item", "corporate_registration_number"];

/** 꼭 적어야 하는데 비어 있는가. */
export function lacks(values: BusinessValues, field: BusinessField): boolean {
  return !OPTIONAL.includes(field) && values[field].trim() === "";
}

/** 흐리게 읽혀 회원이 등록증과 맞춰 볼 칸인가. */
export function isUnsure(reading: CertificateReading | null, field: BusinessField): boolean {
  const read = field === "representative_name" ? "representative" : field;
  return reading?.unsure.includes(read) ?? false;
}

/** 이 셋은 함께만 확인돼요: 어느 하나가 다른지는 국세청이 말하지 않아요. */
const TOGETHER: readonly BusinessField[] = [
  "registration_number",
  "opened_on",
  "representative_name",
];

/** 국세청 기록과 달라 받지 않은 신청의 칸들. */
export function differingFields(made: Claim | undefined): BusinessField[] {
  const named: readonly string[] = made?.differing_fields ?? [];
  return (Object.keys(valuesOf(null)) as BusinessField[]).filter((field) =>
    named.includes(field === "representative_name" ? "representative" : field),
  );
}

/** 다른 칸 아래에 보일 말. 셋이 맞으면 나머지 칸(`differs`)은 등록증 사진으로 확인돼요. */
export function differsHow(field: BusinessField): "oneOfThree" | "differs" {
  return TOGETHER.includes(field) ? "oneOfThree" : "differs";
}

/** 칸의 값으로 만든 사업자 신청. */
export function businessClaimOf(
  values: BusinessValues,
  papers: Pick<NewBusinessClaim, "certificate_id" | "delegated">,
): Schemas["NewClaim"] {
  const said = (field: BusinessField) => values[field].trim();
  return {
    kind: "business",
    registration_number: said("registration_number").replace(/\D/g, ""),
    trade_name: said("trade_name"),
    representative_name: said("representative_name"),
    opened_on: values.opened_on,
    address: said("address"),
    ...(said("sector") && { sector: said("sector") }),
    ...(said("item") && { item: said("item") }),
    ...(said("corporate_registration_number") && {
      corporate_registration_number: said("corporate_registration_number"),
    }),
    ...papers,
  };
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

/** 초대 링크: 이 주소를 열면 로그인·가입 뒤 사무소에 합류해요. */
export function inviteLink(origin: string, code: string): string {
  return `${origin}${ROUTES.invite(code)}`;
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

/** 올릴 수 있는 서류 파일: 사진(JPEG·PNG)이나 PDF. */
export const DOCUMENT_ACCEPT = "image/jpeg,image/png,application/pdf";

/** 이보다 긴 변의 사진은 줄여 보내요. 서류 글자는 이 크기로 충분히 읽혀요. */
const LONGEST_EDGE_PX = 2400;

/** 사진은 긴 변을 `LONGEST_EDGE_PX` 로 줄인 JPEG 으로(휴대폰 사진은 수 MB), PDF 는 그대로. */
async function shrink(file: File): Promise<Blob> {
  if (file.type === "application/pdf") return file;
  const bitmap = await createImageBitmap(file);
  const scale = Math.min(1, LONGEST_EDGE_PX / Math.max(bitmap.width, bitmap.height));
  if (scale === 1) {
    bitmap.close();
    return file;
  }
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(bitmap.width * scale);
  canvas.height = Math.round(bitmap.height * scale);
  canvas.getContext("2d")?.drawImage(bitmap, 0, 0, canvas.width, canvas.height);
  bitmap.close();
  return new Promise((resolve, reject) =>
    canvas.toBlob(
      (blob) => (blob ? resolve(blob) : reject(new Error("the photo did not shrink"))),
      "image/jpeg",
      0.9,
    ),
  );
}

/** 위임장·인감증명서를 낼 때 회원이 확인하는 글(`organization.paper.statement`)의 판. */
export const PAPER_STATEMENT: NonNullable<
  operations["uploadDocument"]["parameters"]["query"]["statement"]
> = "2026-12-24";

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

/** 아직 읽기를 기다리거나 읽는 중인가. */
export function isBeingRead(document: MyDocument): boolean {
  return document.state === "waiting" || document.state === "reading";
}

/** 사업자번호를 읽기 쉽게: 123-45-67890. */
export function formatBusinessNo(businessNo: string): string {
  return businessNo.length === 10
    ? `${businessNo.slice(0, 3)}-${businessNo.slice(3, 5)}-${businessNo.slice(5)}`
    : businessNo;
}

/** 조직의 이름. 아직 이름을 모르면 등록번호. */
export function organizationName(organization: Organization): string {
  return organization.name ?? formatBusinessNo(organization.registration_number);
}

const DAY = new Intl.DateTimeFormat("ko-KR", { dateStyle: "long", timeZone: "Asia/Seoul" });

/** 날짜나 때를 서울의 "2026년 12월 1일"로. */
export function formatDay(at: string): string {
  return DAY.format(new Date(at));
}
