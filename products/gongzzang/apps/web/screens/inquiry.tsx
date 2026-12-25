/** @jsxImportSource @perfectory/ui */
"use client";

import { TextButton } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { useInquiryAddress } from "@/lib/inquiry";

/** 고객센터에 메일을 쓰는 글. 메일을 받을 준비가 되기 전에는 보이지 않아요. */
export function Inquiry({ children }: { readonly children?: string }): React.ReactElement | null {
  const t = useTranslations("frame");
  const address = useInquiryAddress();
  if (!address) return null;
  return (
    <TextButton size="body-small" href={`mailto:${address}`}>
      {children ?? t("inquiry")}
    </TextButton>
  );
}
