/** @jsxImportSource @perfectory/ui */
"use client";

import type { ConsentAction, Organization } from "@perfectory/platform/member";
import { Alert, RadioCards, Skeleton } from "@perfectory/ui";
import { organizationName } from "@/lib/data/business";
import sellWords from "@/lib/i18n/messages/sell.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { firstLacking, isSaid } from "@/lib/listings/answers";
import type { Answers } from "@/lib/listings/schema";
import { Agree } from "../gate/agree";
import { Named } from "./named";
import { Seen } from "./seen";

const useTranslations = translationsFrom(sellWords);

/** 직거래 매물을 올릴 때 묻는 약관과, 회원이 고른 판들. */
export interface Asks {
  readonly terms: ConsentAction | undefined;
  readonly on: ReadonlySet<string>;
  readonly onChange: (on: ReadonlySet<string>) => void;
}

/** 이대로 올릴까요: 손님이 볼 카드와, 누구 이름으로 올리는지. */
export function CheckStep({
  answers,
  listers,
  lister,
  onLister,
  asks,
}: {
  readonly answers: Answers;
  readonly listers: readonly Organization[];
  readonly lister: Organization;
  readonly onLister: (id: string) => void;
  readonly asks: Asks;
}): React.ReactElement {
  const t = useTranslations("sell.check");
  const direct = lister.kind === "business";
  const { terms, on, onChange } = asks;
  return (
    <>
      <Named name={t("seen")}>
        {isSaid(answers) ? (
          <Seen answers={answers} method={direct ? "direct" : "brokerage"} />
        ) : (
          <Skeleton size="block" />
        )}
      </Named>
      {listers.length > 1 && (
        <Named name={t("who")}>
          <RadioCards
            label={t("who")}
            value={lister.organization_id}
            onChange={onLister}
            items={listers.map((each) => ({
              value: each.organization_id,
              label: organizationName(each),
            }))}
          />
        </Named>
      )}
      <Alert icon="check" color="blue" title={t("by", { name: organizationName(lister) })}>
        {t(direct ? "direct" : "brokerage")}
      </Alert>
      {firstLacking(answers) === "advertised" && (
        <Alert icon="bell" color="yellow">
          {t("advertised")}
        </Alert>
      )}
      {direct && terms && terms.offered.length > 0 && (
        <Agree terms={{ ...terms, required: [] }} on={on} onChange={onChange} />
      )}
    </>
  );
}
