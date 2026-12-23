"use client";

import { useTranslations } from "next-intl";
import { useState } from "react";
import { BrokerageClaim } from "@/components/brokerages/brokerage-claim";
import { BusinessClaim } from "@/components/businesses/business-claim";

const CLAIMS = { brokerage: BrokerageClaim, business: BusinessClaim } as const;
const KINDS = ["brokerage", "business"] as const;

/** 중개사무소인지 사업자인지 먼저 고르고, 고른 쪽의 인증만 보여요. 바꿔 골라도 적던 것은 남아요. */
export function ClaimChoice(): React.ReactElement {
  const t = useTranslations("brokerage.page");
  const [chosen, setChosen] = useState<(typeof KINDS)[number] | null>(null);

  return (
    <div className="flex flex-col gap-6">
      <fieldset>
        <legend className="mb-3 text-lg font-semibold text-ink">{t("which")}</legend>
        <div className="flex flex-col gap-2">
          {KINDS.map((kind) => (
            <label
              key={kind}
              className="flex min-h-12 cursor-pointer items-center gap-3 rounded-md border border-hairline px-4 py-3 text-ink has-checked:border-primary has-focus-visible:ring-2 has-focus-visible:ring-primary"
            >
              <input
                type="radio"
                name="claim-kind"
                className="size-5 shrink-0 accent-primary-active"
                checked={chosen === kind}
                onChange={() => setChosen(kind)}
              />
              {t(`kind.${kind}`)}
            </label>
          ))}
        </div>
      </fieldset>
      {KINDS.map((kind) => {
        const Claim = CLAIMS[kind];
        return (
          <div key={kind} hidden={chosen !== kind}>
            <Claim />
          </div>
        );
      })}
    </div>
  );
}
