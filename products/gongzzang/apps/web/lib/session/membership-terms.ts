import { koreaToday } from "@perfectory/korean";
import {
  actionConsentTerms,
  type ConsentAction,
  type ConsentTerms,
  type ConsentTermsRow,
  consentTermsVersion,
  consentTermsVersions,
} from "@perfectory/platform/member";
import { openClient } from "@/lib/platform/server";

/** 로그인하지 않은 사람에게 묻는 가입의 지금 판과, 본인인증을 할 수 있는지. */
export const membershipTerms = async (): Promise<ConsentAction> =>
  (await actionConsentTerms({ client: openClient(), path: { action: "membership" } })).data;

export interface TermsToRead {
  /** 낸 판들, 늦게 시행하는 것부터: 예정된 판, 지금의 판, 지난 판. */
  readonly versions: readonly ConsentTermsRow[];
  /** 그 가운데 보일 판의 글. 낸 판이 없으면 `null`. */
  readonly shown: ConsentTerms | null;
}

/** 약관 하나. 고른 판(`of`)이 없으면 지금의 판이고, 아직 하나도 시행하지 않았으면 먼저 시행할 판이에요. */
export async function readTerms(
  kind: ConsentTerms["kind"],
  of: string | undefined,
): Promise<TermsToRead> {
  const client = openClient();
  const versions = (await consentTermsVersions({ client })).data.filter((one) => one.kind === kind);
  const today = koreaToday();
  const one =
    versions.find(({ terms_id }) => terms_id === of) ??
    versions.find(({ effective_from }) => effective_from <= today) ??
    versions.at(-1);
  if (!one) return { versions, shown: null };
  const path = { terms_id: one.terms_id };
  return { versions, shown: (await consentTermsVersion({ client, path })).data };
}
