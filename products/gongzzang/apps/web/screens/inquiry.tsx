/** @jsxImportSource @perfectory/ui */
"use client";

import { TextButton } from "@perfectory/ui";
import commonWords from "@/lib/i18n/ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { useInquiryAddress } from "@/lib/inquiry";

const useTranslations = translationsFrom(commonWords);

/** 고객센터에 메일을 쓰는 글. 메일 프로그램이 없는 분도 쓰도록 주소도 보여요. 메일을 받을 준비가 되기 전에는 보이지 않아요. */
export function Inquiry({
  children,
  subject,
}: {
  readonly children?: string;
  /** 메일의 제목: 무엇을 묻는지 직원이 문의함에서 바로 알아요. */
  readonly subject?: string;
}): React.ReactElement | null {
  const t = useTranslations("frame");
  const address = useInquiryAddress();
  if (!address) return null;
  const query = subject ? `?subject=${encodeURIComponent(subject)}` : "";
  return (
    <TextButton size="body-small" href={`mailto:${address}${query}`}>
      {`${children ?? t("inquiry")} (${address})`}
    </TextButton>
  );
}
