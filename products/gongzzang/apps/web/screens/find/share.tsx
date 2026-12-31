/** @jsxImportSource @perfectory/ui */
"use client";

import { IconButton, toast } from "@perfectory/ui";
import findListingWords from "@/lib/i18n/messages/find-listing.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";

const useTranslations = translationsFrom(findListingWords);

/** 지금 주소를 남에게 줘요: 휴대폰은 폰의 공유 창으로, 없으면 복사해요. */
export function ShareButton(): React.ReactElement {
  const t = useTranslations("find.share");
  const share = async () => {
    const url = location.href;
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
