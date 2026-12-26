"use client";

import { NextIntlClientProvider, useLocale, useTranslations } from "next-intl";
import type { ReactNode } from "react";

/**
 * 서버가 이 화면보다 먼저 새 값을 말하면 그 값의 글이 없어요. 이름공간과 이름이 그대로 보이는 대신
 * 「알 수 없음」이라 하고, 덧붙이는 설명(`what`·`note`)은 비워요.
 */
export function KnownWords({ children }: { readonly children: ReactNode }): React.ReactElement {
  const unknown = useTranslations("common")("unknown");
  return (
    <NextIntlClientProvider
      locale={useLocale()}
      getMessageFallback={({ key }) =>
        key.split(".").some((part) => part === "what" || part === "note") ? "" : unknown
      }
    >
      {children}
    </NextIntlClientProvider>
  );
}
