/** @jsxImportSource @perfectory/ui */

import type { ReactNode } from "react";
import commonWords from "@/lib/i18n/ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { Gate } from "@/parts/gate";

const useTranslations = translationsFrom(commonWords);

/** 로그인, 약관, 막힌 곳: 메뉴 없이 혼자 서는 화면의 틀. */
export function GateFrame({ children }: { readonly children: ReactNode }): React.ReactElement {
  const t = useTranslations("frame");
  return (
    <Gate brand={t("brand")} home={ROUTES.listings.index}>
      {children}
    </Gate>
  );
}
