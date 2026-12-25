"use client";

import { useTranslations } from "next-intl";

import { BusinessClaim } from "@/components/organizations/business-claim";
import { OfficeClaim } from "@/components/organizations/office-claim";
import { RadioCards } from "@/components/organizations/radio-cards";
import type { OrganizationKind } from "@/lib/members/organizations";

const CLAIMS = { brokerage: OfficeClaim, business: BusinessClaim } as const;
const KINDS = ["brokerage", "business"] as const;

/**
 * 중개사무소인지 사업자인지 먼저 고르고, 고른 쪽의 인증만 보여요. 바꿔 골라도 적던 것은 남아요. 이미 소속이 있으면 한쪽만
 * 할 수 있어 묻지 않아요(`ask`).
 */
export function ClaimChoice({
  ask,
  chosen,
  onChoose,
}: {
  readonly ask: boolean;
  readonly chosen: OrganizationKind | null;
  readonly onChoose: (kind: OrganizationKind | null) => void;
}): React.ReactElement {
  const t = useTranslations("organization.choose");

  return (
    <div className="flex flex-col gap-6">
      {ask && (
        <RadioCards
          name="claim-kind"
          legend={t("which")}
          options={KINDS.map((kind) => ({ value: kind, label: t(`kind.${kind}`) }))}
          chosen={chosen}
          onChoose={onChoose}
        />
      )}
      {KINDS.map((kind) => {
        const Claim = CLAIMS[kind];
        return (
          <div key={kind} hidden={chosen !== kind}>
            <Claim onAccepted={() => onChoose(null)} />
          </div>
        );
      })}
    </div>
  );
}
