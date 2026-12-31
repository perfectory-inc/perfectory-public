"use client";

import { PlatformError } from "@perfectory/platform";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { useState } from "react";
import { ReadError } from "@/lib/http/public-read";

/** 고쳐 묻지 않으면 답이 같아요(4xx). 너무 잦다는 답(429)과 늦었다는 답(408)은 다시 물어볼 만해요. */
const refused = (error: unknown): boolean =>
  (error instanceof PlatformError || error instanceof ReadError) &&
  error.status >= 400 &&
  error.status < 500 &&
  error.status !== 408 &&
  error.status !== 429;

/**
 * 읽지 못하면 한 번 더 읽어 봐요. 이미 오래 기다린 것은 다시 기다리지 않고 못 읽었다고 말해요.
 *
 * `networkMode`: 처음 값(`online`)은 인터넷이 끊긴 동안 실패하지 않고 멈춰 있어, 화면이 끝없이 도는 표시로 남아요.
 * 바로 실패를 말하고, 이어지면 다시 읽어요.
 */
const waitedLong = (error: unknown): boolean =>
  (error instanceof PlatformError && error.status === 504) ||
  (error instanceof DOMException && error.name === "TimeoutError");

/** 읽은 것을 이만큼은 다시 묻지 않고 보여요. */
export const KEPT_MS = 30_000;

export function makeQueryClient(): QueryClient {
  return new QueryClient({
    defaultOptions: {
      queries: {
        staleTime: KEPT_MS,
        refetchOnWindowFocus: false,
        retry: (failures, error) => failures < 1 && !refused(error) && !waitedLong(error),
        networkMode: "always",
        refetchOnReconnect: true,
      },
      mutations: { networkMode: "always" },
    },
  });
}

export function QueryProvider({ children }: { children: React.ReactNode }) {
  const [client] = useState(() => makeQueryClient());
  return <QueryClientProvider client={client}>{children}</QueryClientProvider>;
}
