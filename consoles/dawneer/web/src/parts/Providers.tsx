"use client";

import { I18nProvider, RouterProvider, Toasts } from "@perfectory/ui";
import { clientKeeping } from "@perfectory/ui/client";
import { QueryClientProvider } from "@tanstack/react-query";
import { useRouter } from "next/navigation";
import { type ReactNode, useState } from "react";

export function Providers({ children }: { children: ReactNode }) {
  const router = useRouter();
  const [queries] = useState(() => clientKeeping(0));
  return (
    <QueryClientProvider client={queries}>
      <I18nProvider locale="ko-KR">
        <RouterProvider navigate={(path) => router.push(path)}>
          {children}
          <Toasts />
        </RouterProvider>
      </I18nProvider>
    </QueryClientProvider>
  );
}
