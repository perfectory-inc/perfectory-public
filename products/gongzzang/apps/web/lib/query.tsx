"use client";

import { clientKeeping } from "@perfectory/ui/client";
import { type QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { useState } from "react";

/** 읽은 것을 이만큼은 다시 묻지 않고 보여요. */
export const KEPT_MS = 30_000;

export const makeQueryClient = (): QueryClient => clientKeeping(KEPT_MS);

export function QueryProvider({ children }: { children: React.ReactNode }) {
  const [client] = useState(makeQueryClient);
  return <QueryClientProvider client={client}>{children}</QueryClientProvider>;
}
