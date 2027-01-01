/** @jsxImportSource @perfectory/ui */
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { ROUTES } from "@/lib/routes";
import { Gate } from "@/parts/gate";
import { LegalLinks } from "../legal/links";

/** 로그인, 약관, 막힌 곳: 메뉴 없이 혼자 서는 화면의 틀. */
export function GateFrame({
  reading = false,
  children,
}: {
  /** 바닥글이 여는 글이에요. */
  readonly reading?: boolean;
  readonly children: ReactNode;
}): React.ReactElement {
  const t = useTranslations("frame");
  return (
    <Gate
      brand={t("brand")}
      home={ROUTES.listings.index}
      wide={reading}
      foot={<LegalLinks apart={!reading} />}
    >
      {children}
    </Gate>
  );
}
