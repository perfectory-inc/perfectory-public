/** @jsxImportSource @perfectory/ui */
"use client";

import { List, ListRow, toast } from "@perfectory/ui";
import { useInterest } from "@/lib/data/interests";
import findCardWords from "@/lib/i18n/messages/find-card.ko.json";
import keptWords from "@/lib/i18n/messages/kept.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { TARGETS } from "../find/heart";

const useTranslations = translationsFrom(findCardWords, keptWords);

/** 담았는데 이제는 볼 수 없는 것. 누르면 목록에서 빠져요. */
export function Gone({
  of,
  id,
}: {
  readonly of: keyof typeof TARGETS;
  readonly id: string;
}): React.ReactElement {
  const t = useTranslations("kept.gone");
  const failed = useTranslations(`find.heart.${of}`)("failed");
  const { toggle } = useInterest({ target_kind: TARGETS[of], target_id: id });
  const drop = () => toggle.mutate(false, { onError: () => toast(failed, { done: false }) });
  return (
    <List>
      <ListRow icon="lock" title={t(of)} note={t("what")} side={t("drop")} onPress={drop} />
    </List>
  );
}
