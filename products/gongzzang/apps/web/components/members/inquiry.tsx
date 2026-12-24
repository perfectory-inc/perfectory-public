"use client";

import { Button } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { createContext, useContext } from "react";

const Address = createContext<string | undefined>(undefined);

/** 문의를 받는 이메일 주소(서버의 `INQUIRY_ADDRESS`)를 화면 전체에 줘요. 받을 준비가 안 됐으면 없어요. */
export const InquiryAddress = Address.Provider;

/** 고객센터에 메일을 쓰는 단추. 메일을 받을 준비가 되기 전에는 보이지 않아요. */
export function Inquiry(): React.ReactElement | null {
  const t = useTranslations("inquiry");
  const address = useContext(Address);
  if (!address) return null;
  return (
    <Button asChild variant="link" className="self-start px-0">
      <a href={`mailto:${address}`}>{t("write", { address })}</a>
    </Button>
  );
}
