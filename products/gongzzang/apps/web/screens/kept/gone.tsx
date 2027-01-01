/** @jsxImportSource @perfectory/ui */
"use client";

import { List, ListRow } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { useInterest } from "@/lib/data/interests";
import { TARGETS } from "../find/heart";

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
  const { toggle } = useInterest({ target_kind: TARGETS[of], target_id: id }, failed);
  return (
    <List>
      <ListRow
        icon="lock"
        title={t(of)}
        note={t("what")}
        side={t("drop")}
        onPress={() => toggle.send(false)}
      />
    </List>
  );
}
