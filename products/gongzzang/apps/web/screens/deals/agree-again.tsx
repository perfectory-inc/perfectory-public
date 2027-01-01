/** @jsxImportSource @perfectory/ui */
"use client";

import type { DealNotice, DealRequest, DealSide } from "@perfectory/platform/member";
import { Alert, Button, Stack } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { useAgreeAgain } from "@/lib/data/deals";
import { useDealing } from "./dealing";
import { Money } from "./terms";

/** 맡을 중개법인이나 전하는 정보가 바뀌어 멈춘 의뢰. 다시 동의하면 이어서 찾아요. */
export function Again({
  id,
  side,
  why,
  notice,
}: {
  readonly id: string;
  readonly side: DealSide;
  readonly why: NonNullable<DealRequest["must_agree_again"]>;
  readonly notice: DealNotice;
}): React.ReactElement {
  const t = useTranslations("deals.deal.again");
  const agreeAgain = useAgreeAgain(id);
  const { agree, submit, busy, refused } = useDealing(
    notice,
    null,
    (_, notice_version, once) => agreeAgain(notice_version, once),
    () => {},
  );
  return (
    <Stack gap="12" align="start">
      <Alert color="yellow" icon="document">
        {t(why)}
      </Alert>
      <Money of={notice.words[side]} />
      {agree}
      {refused}
      <Button loading={busy} onPress={submit}>
        {t("agree")}
      </Button>
    </Stack>
  );
}
