/**
 * 사업자 인증(직거래): 회원 서비스가 사업자번호·개업일과 본인인증 결과의 실명을 국세청 진위확인에 물어, 계속사업자의
 * 대표면 그 사업자로 올려요. 그 사업자로 자기 매물을 직접 내요. 휴업·폐업이면 거절돼요. 공짱 API 가 옮겨 줘요.
 */

import { z } from "zod";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";

export const BUSINESSES_QUERY_KEY = ["businesses"] as const;

const MembershipSchema = z.object({
  business_id: z.string(),
  business_no: z.string(),
  verified_by: z.enum(["nts", "staff", "gongzzang-import"]),
  since: z.string(),
});

export type BusinessMembership = z.infer<typeof MembershipSchema>;

/** `GET /me/businesses` — 내가 대표로 인증된 사업자. 비었으면 직거래 매물을 낼 수 없어요. */
export async function fetchMyBusinesses(): Promise<BusinessMembership[]> {
  const json = await apiProxyClient.myBusinesses.getJson<unknown>();
  return z.object({ businesses: z.array(MembershipSchema) }).parse(json).businesses;
}

/** `POST /me/businesses` — 사업자번호(하이픈 빼고 10자리)·개업일과 본인인증 결과 토큰으로 인증해요. */
export async function claimBusiness(
  businessNo: string,
  startDate: string,
  identityToken: string,
): Promise<BusinessMembership> {
  const json = await apiProxyClient.businessClaim.postJson<unknown>({
    json: {
      business_no: businessNo.replace(/[^0-9]/g, ""),
      start_date: startDate,
      identity_token: identityToken,
    },
  });
  return MembershipSchema.parse(json);
}

/** 사업자번호를 읽기 쉽게: 123-45-67890. */
export function formatBusinessNo(businessNo: string): string {
  return businessNo.length === 10
    ? `${businessNo.slice(0, 3)}-${businessNo.slice(3, 5)}-${businessNo.slice(5)}`
    : businessNo;
}
