/**
 * 사업자 인증(직거래): 회원 서비스가 사업자번호·개업일·상호·사업장 주소와 본인인증 결과의 실명을 국세청 진위확인에 물어
 * 모두 맞고 계속사업자면 신청을 받아요. 주소를 장소로 놓는 몇 분 동안 '확인 중'이고, 그다음 대표로 올리거나 중개사무소면
 * 거절하거나(중개사 인증으로) 다른 대표가 있으면 직원 확인으로 보내요. 그 사업자로 자기 매물을 직접 내요. 공짱 API 가
 * 옮겨 줘요.
 */

import { z } from "zod";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";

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
}

/**
 * `POST /me/businesses` — 사업자등록증의 값과 본인인증 결과 토큰으로 신청해요. 이미 대표면 그 사업자, 국세청이 맞다고
 * 하면 신청(확인 중 또는 직원 확인)을 돌려줘요.
 */
export async function claimBusiness(
  certificate: BusinessCertificate,
  identityToken: string,
): Promise<BusinessMembership | BusinessClaimState> {
  const json = await apiProxyClient.businessClaim.postJson<unknown>({
    json: {
      business_no: certificate.businessNo.replace(/[^0-9]/g, ""),
      start_date: certificate.startDate,
      trade_name: certificate.tradeName.trim(),
      address: certificate.address.trim(),
      identity_token: identityToken,
    },
  });
  return z.union([MembershipSchema, ClaimSchema]).parse(json);
}

/** 사업자번호를 읽기 쉽게: 123-45-67890. */
export function formatBusinessNo(businessNo: string): string {
  return businessNo.length === 10
    ? `${businessNo.slice(0, 3)}-${businessNo.slice(3, 5)}-${businessNo.slice(5)}`
    : businessNo;
}
