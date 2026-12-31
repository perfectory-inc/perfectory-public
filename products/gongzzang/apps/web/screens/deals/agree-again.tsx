/** @jsxImportSource @perfectory/ui */
"use client";

import type { DealNotice, DealRequest } from "@perfectory/platform/member";
import { Alert, Button, Stack } from "@perfectory/ui";
import { useDealAct } from "@/lib/data/deals";
import dealsDealWords from "@/lib/i18n/messages/deals-deal.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { useDealing } from "./dealing";

const useTranslations = translationsFrom(dealsDealWords);

/** 맡을 중개법인이나 전하는 정보가 바뀌어 멈춘 의뢰. 다시 동의하면 이어서 찾아요. */
export function Again({
  id,
  why,
  notice,
}: {
  readonly id: string;
  readonly why: NonNullable<DealRequest["must_agree_again"]>;
  readonly notice: DealNotice;
}): React.ReactElement {
  const t = useTranslations("deals.deal.again");
  const act = useDealAct(id);
  const { agree, submit, busy, refused } = useDealing(
    notice,
    (notice_version) => act.mutateAsync({ do: "agree", notice_version }),
    () => {},
  );
  return (
    <Stack gap="12" align="start">
      <Alert color="yellow" icon="document">
        {t(why)}
      </Alert>
      {agree}
      {refused}
      <Button loading={busy} onPress={submit}>
        {t("agree")}
      </Button>
    </Stack>
  );
}
