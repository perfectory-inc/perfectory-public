/** @jsxImportSource @perfectory/ui */
"use client";

import { I18nProvider, RouterProvider, Toasts } from "@perfectory/ui";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import type { ReactNode } from "react";
import { Offline } from "./offline";

/** 부품이 앱에서 받는 것: 말, 우리 주소를 여는 길, 알림이 뜨는 자리. */
export function Providers({ children }: { readonly children: ReactNode }): React.ReactElement {
  const router = useRouter();
  return (
    <I18nProvider locale="ko-KR">
      <RouterProvider navigate={(path) => router.push(path as Route)}>
        {children}
        <Offline />
        <Toasts />
      </RouterProvider>
    </I18nProvider>
  );
}
