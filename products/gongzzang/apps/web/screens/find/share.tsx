/** @jsxImportSource @perfectory/ui */
"use client";

import { IconButton, toast } from "@perfectory/ui";
import { useTranslations } from "next-intl";

/** 지금 주소나 그것의 제 주소(`path`)를 남에게 줘요: 휴대폰은 폰의 공유 창으로, 없으면 복사해요. */
export function ShareButton({ path }: { readonly path?: string }): React.ReactElement {
  const t = useTranslations("find.share");
  const share = async () => {
    const url = path ? `${location.origin}${path}` : location.href;
    if (matchMedia("(pointer: coarse)").matches && navigator.share) {
      // 창을 그냥 닫은 것은 실패가 아니에요.
      return navigator.share({ url }).catch(() => undefined);
    }
    await navigator.clipboard
      .writeText(url)
      .then(() => toast(t("copied")))
      .catch(() => toast(t("failed"), { done: false }));
  };
  return <IconButton icon="share" label={t("button")} onPress={() => void share()} />;
}
