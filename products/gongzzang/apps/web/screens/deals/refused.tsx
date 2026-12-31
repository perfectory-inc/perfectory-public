/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert } from "@perfectory/ui";
import { refusalOf } from "@/lib/api/refusal";
import dealsDealWords from "@/lib/i18n/messages/deals-deal.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import { Failure } from "../gate/pieces";

const useTranslations = translationsFrom(dealsDealWords);

/** 의뢰하지 못한 이유. 요율이 바뀐 것은 다시 보면 돼요. */
export function Refused({ of: error }: { readonly of: unknown }): React.ReactElement | null {
  const t = useTranslations("deals.refused");
  if (!error) return null;
  const { code } = refusalOf(error);
  const why = typeof code === "string" && wordOf(t, code);
  if (!why) return <Failure of={error} fallback={t("other")} />;
  const changed = code === "notice_changed" || code === "consent_required";
  return (
    <div role="alert">
      <Alert color={changed ? "yellow" : "red"} icon="warning">
        {why}
      </Alert>
    </div>
  );
}
