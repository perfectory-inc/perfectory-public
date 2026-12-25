/**
 * 중개사무소와 사업자: 신청하고, 소속으로 들어가고, 대표가 사람을 부르고 직위를 정해요. 소속이 곧 매물을 올릴 자격이에요.
 * 규칙은 플랫폼의 회원 서비스가 정해요. 여기에는 화면이 같이 쓰는 셈과, 생성된 함수에 더할 것만 있어요.
 */

import {
  type CertificateReading,
  type Claim,
  type Membership,
  type MyDocument,
  type NewBusinessClaim,
  type NewClaim,
  type Organization,
  type UploadDocumentData,
  uploadDocument,
} from "@perfectory/platform/member";
import {
  colleaguesOptions,
  myClaimsQueryKey,
  myDocumentOptions,
  myMembershipsQueryKey,
  organizationMembersQueryKey,
} from "@perfectory/platform/member/query";
import type { QueryClient } from "@tanstack/react-query";
import { withoutHeic } from "@/lib/media/heic";
import { ROUTES } from "@/lib/routes";

/** 신청하거나 합류하거나 나간 뒤: 나의 소속과 신청을 다시 읽어요. */
export async function businessChanged(queryClient: QueryClient): Promise<void> {
  await Promise.all(
    [myMembershipsQueryKey(), myClaimsQueryKey()].map((queryKey) =>
      queryClient.invalidateQueries({ queryKey }),
    ),
  );
}

/** 함께하는 사람들의 이름과 직위. 이름은 서버가 하나씩 풀어 주는 것이라 몇 분 들고 있어요. */
export const colleaguesQuery = (organization_id: string) => ({
  ...colleaguesOptions({ path: { organization_id } }),
  staleTime: 5 * 60_000,
});

/** 대표가 직위를 바꾸거나 내보낸 뒤: 그 사무소의 사람들을 다시 읽어요. */
export async function peopleChanged(
  queryClient: QueryClient,
  organization_id: string,
): Promise<void> {
  const path = { organization_id };
  await Promise.all(
    [organizationMembersQueryKey({ path }), colleaguesQuery(organization_id).queryKey].map(
      (queryKey) => queryClient.invalidateQueries({ queryKey }),
    ),
  );
}

/** 읽는 동안 다시 묻는 간격. 보통 몇 초면 끝나요. */
const READING_REFETCH_MS = 1_500;

/** 내가 올린 서류 하나: 다 읽힐 때까지 다시 물어요. */
export const paperOptions = (document_id: string) => ({
  ...myDocumentOptions({ path: { document_id } }),
  refetchInterval: ({ state }: { state: { data: MyDocument | undefined } }) =>
    state.data && isBeingRead(state.data) ? READING_REFETCH_MS : (false as const),
});

/** 서류를 올려요: 사진은 줄이고 HEIC 는 JPEG 으로. `listingId` 를 주면 그 내 매물에 붙고, `stated` 는 회원이 `PAPER_STATEMENT` 의 글을 확인했다는 뜻이에요. */
export async function uploadPaper(
  kind: UploadDocumentData["query"]["kind"],
  file: File,
  { listingId, stated }: { listingId?: string | undefined; stated?: boolean | undefined } = {},
): Promise<MyDocument> {
  const { data } = await uploadDocument({
    body: await shrink(await withoutHeic(file)),
    query: {
      kind,
      ...(listingId && { listing_id: listingId }),
      ...(stated && { statement: PAPER_STATEMENT }),
    },
  });
  return data;
}

/** 대표가 줄 수 있는 직위. */
export const STAFF_ROLES = ["broker", "assistant"] as const;
export type StaffRole = (typeof STAFF_ROLES)[number];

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

/** 법인등록번호가 있는 사업자등록번호의 가운데 두 자리: 영리법인의 본점과 지점. */
const CORPORATION = /^\d{3}(81|85|86|87|88)\d{5}$/;

/** 꼭 적어야 하는데 비어 있는가. 법인이면 법인등록번호도 적어요. */
export function lacks(values: BusinessValues, field: BusinessField): boolean {
  const asked =
    field === "corporate_registration_number"
      ? CORPORATION.test(values.registration_number.replace(/\D/g, ""))
      : !OPTIONAL.includes(field);
  return asked && values[field].trim() === "";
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
): NewClaim {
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

/** 초대 링크: 이 주소를 열면 로그인·가입 뒤 사무소에 합류해요. */
export function inviteLink(origin: string, code: string): string {
  return `${origin}${ROUTES.invite(code)}`;
}

/** 올릴 수 있는 서류 파일: 사진(JPEG·PNG)이나 PDF. */
export const DOCUMENT_ACCEPT = "image/jpeg,image/png,application/pdf";

/** 이보다 긴 변의 사진은 줄여 보내요. 서류 글자는 이 크기로 충분히 읽혀요. */
const LONGEST_EDGE_PX = 2400;

/** 사진은 긴 변을 `longest` 로 줄인 JPEG 으로(휴대폰 사진은 수 MB), PDF 는 그대로. */
export async function shrink(file: File, longest = LONGEST_EDGE_PX): Promise<Blob> {
  if (file.type === "application/pdf") return file;
  const bitmap = await createImageBitmap(file);
  const scale = Math.min(1, longest / Math.max(bitmap.width, bitmap.height));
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
export const PAPER_STATEMENT: NonNullable<UploadDocumentData["query"]["statement"]> = "2026-12-24";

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
export function organizationName({ name, registration_number, workplaces }: Organization): string {
  return name ?? registration_number ?? formatBusinessNo(workplaces[0]?.registration_number ?? "");
}

const DAY = new Intl.DateTimeFormat("ko-KR", { dateStyle: "long", timeZone: "Asia/Seoul" });

/** 날짜나 때를 서울의 "2026년 12월 1일"로. */
export function formatDay(at: string): string {
  return DAY.format(new Date(at));
}
