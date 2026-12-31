/** @jsxImportSource @perfectory/ui */
"use client";

import { PlatformError } from "@perfectory/platform";
import type { Violation } from "@perfectory/platform/listing";
import { Alert, Stack, TextButton } from "@perfectory/ui";
import { refusalDetail, refusalOf } from "@/lib/api/refusal";
import sellSavedWords from "@/lib/i18n/messages/sell-saved.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { Inquiry } from "../inquiry";
import { useMissing } from "./missing";
import type { Writing } from "./writing";

const useTranslations = translationsFrom(sellSavedWords);

/** 서버가 칸의 모양을 몰라요: 이 화면이 열린 뒤 새 판이 배포됐을 수 있어요. */
const isOlder = (error: unknown) =>
  refusalOf(error).code === "bad_fields" ||
  (error instanceof PlatformError && error.status === 400);

/** 그사이 매물이 다른 판이 됐어요. */
export const isMoved = (error: unknown) => error instanceof PlatformError && error.status === 412;

/** 보내지 못한 이유. 새로 고치면 될 수 있을 때는 적던 것을 두고 새로 고쳐요. */
export function NotSaved({
  of: error,
  writing,
}: {
  readonly of: unknown;
  readonly writing: Writing;
}): React.ReactElement {
  const t = useTranslations("sell.notSaved");
  const missing = useMissing();
  const { code, violations } = refusalOf(error);
  const lacks = code === "missing" ? missing((violations ?? []) as Violation[]) : "";
  const renew = isOlder(error) && !writing.draft.renewed;
  return (
    <div role="alert">
      <Stack gap="8">
        <Alert color="red" icon="warning">
          {renew
            ? t("older")
            : lacks
              ? t("missing", { names: lacks })
              : refusalDetail(error, t("failed"))}
        </Alert>
        {renew && (
          <TextButton size="body-small" onPress={writing.renew}>
            {t("renew")}
          </TextButton>
        )}
        {lacks && (
          <TextButton
            size="body-small"
            onPress={() => {
              writing.change({ advertises: "office" });
              writing.go("advertised", true);
            }}
          >
            {t("fill")}
          </TextButton>
        )}
        {code === "posting_restricted" && <Inquiry />}
      </Stack>
    </div>
  );
}
