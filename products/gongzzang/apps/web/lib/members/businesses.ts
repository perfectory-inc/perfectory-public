/**
 * 사업자 인증(직거래): 회원 서비스가 사업자번호·개업일·상호·사업장 주소와 본인인증한 이름을 국세청 진위확인에 물어
 * 모두 맞고 계속사업자면 신청을 받아요. 주소를 장소로 놓는 몇 분 동안 '확인 중'이고, 그다음 대표로 올리거나 중개사무소면
 * 거절하거나(중개사 인증으로) 애매하거나 회사 담당자의 신청이면 직원 확인으로 보내요. 그 사업자로 자기 매물을 직접 내요. 공짱 API 가
 * 옮겨 줘요.
 */

import { z } from "zod";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import { refusalOf } from "@/lib/api/refusal";

export const BUSINESSES_QUERY_KEY = ["businesses"] as const;
/** 사업자와 신청을 함께 읽는 키. `BUSINESSES_QUERY_KEY` 를 무효로 하면 같이 다시 읽혀요. */
export const BUSINESS_STANDING_QUERY_KEY = ["businesses", "standing"] as const;

const MembershipSchema = z.object({
  business_id: z.string(),
  business_no: z.string(),
  verified_by: z.enum(["nts", "staff", "gongzzang-import"]),
  since: z.string(),
});

export type BusinessMembership = z.infer<typeof MembershipSchema>;

const ClaimSchema = z.object({
  claim_id: z.string(),
  business_no: z.string(),
  trade_name: z.string(),
  state: z.enum([
    "checking",
    "joined",
    "broker_office",
    "represented",
    "address_unchecked",
    "named_in_building",
    "delegated",
    "unconfirmed",
    "refused",
  ]),
  claimed_at: z.string(),
  decided_at: z.string().nullable(),
});

export type BusinessClaimState = z.infer<typeof ClaimSchema>;

const StandingSchema = z.object({
  businesses: z.array(MembershipSchema),
  claims: z.array(ClaimSchema),
});

export type BusinessStanding = z.infer<typeof StandingSchema>;

/** `GET /me/businesses` — 내가 대표로 인증된 사업자와 최근 신청(새것부터). */
export async function fetchMyBusinessStanding(): Promise<BusinessStanding> {
  return StandingSchema.parse(await apiProxyClient.myBusinesses.getJson<unknown>());
}

/** 내가 대표로 인증된 사업자. 비었으면 직거래 매물을 낼 수 없어요. */
export async function fetchMyBusinesses(): Promise<BusinessMembership[]> {
  return (await fetchMyBusinessStanding()).businesses;
}

/** 사업자등록증에 적힌 그대로의 값. */
export interface BusinessCertificate {
  businessNo: string;
  startDate: string;
  tradeName: string;
  address: string;
  /** 대표자 이름 — 대표 본인이면 본인인증한 이름과 같아야 해요. */
  representativeName: string;
  /** 주업태(첫 업태)·주종목(첫 종목) — 국세청이 맞다고 해야 중개사무소 판정에 쓰여요. 비워도 돼요. */
  mainSector: string;
  mainItem: string;
  /** 법인등록번호 — 법인만, 국세청이 같이 확인해요. 비워도 돼요. */
  corpNo?: string;
  /** 칸을 채운 등록증의 id — 직원이 신청과 함께 봐요. 손으로 적었으면 없어요. */
  certificateId?: string;
}

/** 대표가 아닌 회사 담당자의 신청 쪽: 먼저 올린 위임장·인감증명서의 id. */
export interface BusinessAgent {
  powerOfAttorney: string;
  sealCertificate: string;
}

/**
 * `POST /me/businesses` — 사업자등록증의 값으로 신청해요. 이미 대표면 그 사업자, 국세청이 맞다고
 * 하면 신청(확인 중 또는 직원 확인)을 돌려줘요. 회사 담당자는 `agent` 를 함께 보내고, 직원이 서류를 확인해요.
 */
export async function claimBusiness(
  certificate: BusinessCertificate,
  agent?: BusinessAgent,
): Promise<BusinessMembership | BusinessClaimState> {
  const json = await apiProxyClient.businessClaim.postJson<unknown>({
    json: {
      business_no: certificate.businessNo.replace(/[^0-9]/g, ""),
      start_date: certificate.startDate,
      trade_name: certificate.tradeName.trim(),
      address: certificate.address.trim(),
      main_sector: certificate.mainSector.trim(),
      main_item: certificate.mainItem.trim(),
      representative_name: certificate.representativeName.trim(),
      ...(certificate.corpNo?.trim() && { corp_no: certificate.corpNo.trim() }),
      ...(certificate.certificateId && { certificate_id: certificate.certificateId }),
      ...(agent && {
        agent: {
          power_of_attorney: agent.powerOfAttorney,
          seal_certificate: agent.sealCertificate,
        },
      }),
    },
  });
  return z.union([MembershipSchema, ClaimSchema]).parse(json);
}

const ReadingSchema = z.object({
  certificate_id: z.string(),
  business_no: z.string().nullable(),
  unread_reason: z.string().nullable(),
  trade_name: z.string().nullable(),
  corp_no: z.string().nullable(),
  start_date: z.string().nullable(),
  address: z.string().nullable(),
  sectors: z.array(z.string()),
  items: z.array(z.string()),
  /** 흐리게 읽힌 칸(신뢰도가 계약의 문턱보다 낮음): 회원이 사진과 맞춰 확인해요. */
  unsure: z.array(z.string()),
});

/** 등록증 사진에서 읽은 값. 못 읽은 칸은 null 이고, 등록번호를 못 읽으면 `unread_reason` 이 있어요. */
export type CertificateReading = z.infer<typeof ReadingSchema>;

/** 올릴 수 있는 등록증 파일: 사진(JPEG·PNG)이나 PDF. */
export const CERTIFICATE_ACCEPT = "image/jpeg,image/png,application/pdf";

/** 이보다 긴 변의 사진은 줄여 보내요. 등록증 글자는 이 크기로 충분히 읽혀요. */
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

/** 파일의 base64(데이터 URL 의 쉼표 뒤). */
function base64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result).split(",")[1] ?? "");
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
}

/**
 * `POST /me/business-certificates` — 등록증 사진을 올려 한 번 읽어요. 읽은 값으로 신청 칸을 채우고, 사람이 확인해
 * 고친 뒤 신청해요. 중계가 JSON 만 옮겨서 사진은 base64 로 보내요.
 */
export async function uploadBusinessCertificate(file: File): Promise<CertificateReading> {
  const photo = await shrink(file);
  const json = await apiProxyClient.businessCertificate.postJson<unknown>({
    json: { media_type: photo.type, photo: await base64(photo) },
  });
  return ReadingSchema.parse(json);
}

/** 회사 담당자가 내는 서류: 위임장, 대표의 인감증명서. */
export type BusinessDocumentKind = "power_of_attorney" | "seal_certificate" | "title_deed";

/**
 * `POST /me/business-documents` — 회사 담당자의 위임장·인감증명서, 직거래 매물의 등기부 사진을 올려요(직원이 봐요).
 * `listingId` 를 주면 그 내 매물에 붙어요(등기부는 꼭). 신청에 넣을 그 id 를 돌려줘요.
 */
export async function uploadBusinessDocument(
  kind: BusinessDocumentKind,
  file: File,
  listingId?: string,
): Promise<string> {
  const photo = await shrink(file);
  const json = await apiProxyClient.businessDocument.postJson<unknown>({
    json: {
      kind,
      ...(listingId && { listing_id: listingId }),
      media_type: photo.type,
      photo: await base64(photo),
    },
  });
  return z.object({ document_id: z.string() }).parse(json).document_id;
}

/** 사업자번호를 읽기 쉽게: 123-45-67890. */
export function formatBusinessNo(businessNo: string): string {
  return businessNo.length === 10
    ? `${businessNo.slice(0, 3)}-${businessNo.slice(3, 5)}-${businessNo.slice(5)}`
    : businessNo;
}

/** 국세청 기록과 달랐던 칸의 이름(공짱 API 문제 응답의 `fields`). 모르면 비어요. */
export function differingFields(error: unknown): readonly string[] {
  const { fields } = refusalOf(error);
  return Array.isArray(fields) ? fields : [];
}
