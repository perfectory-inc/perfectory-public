import { actionConsentTerms, type ConsentAction } from "@perfectory/platform/member";
import { openClient } from "@/lib/platform/server";

/** 로그인하지 않은 사람에게 묻는 가입의 지금 판과, 본인인증을 할 수 있는지. */
export const membershipTerms = async (): Promise<ConsentAction> =>
  (await actionConsentTerms({ client: openClient(), path: { action: "membership" } })).data;
