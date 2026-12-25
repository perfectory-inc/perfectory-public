"use client";

import { Button } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { useInquiryAddress } from "@/lib/inquiry";

/** 고객센터에 메일을 쓰는 단추. 메일을 받을 준비가 되기 전에는 보이지 않아요. */
export function Inquiry(): React.ReactElement | null {
  const t = useTranslations("inquiry");
  const address = useInquiryAddress();
  if (!address) return null;
  return (
    <Button asChild variant="link" className="self-start px-0">
      <a href={`mailto:${address}`}>{t("write", { address })}</a>
    </Button>
  );
}
