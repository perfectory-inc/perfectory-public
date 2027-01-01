/** @jsxImportSource @perfectory/ui */
import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import { ROUTES } from "@/lib/routes";
import { Gate } from "@/parts/gate";

/** 로그인, 약관, 막힌 곳: 메뉴 없이 혼자 서는 화면의 틀. */
export function GateFrame({ children }: { readonly children: ReactNode }): React.ReactElement {
  const t = useTranslations("frame");
  return (
    <Gate brand={t("brand")} home={ROUTES.listings.index}>
      {children}
    </Gate>
  );
}
