import { QueryClient } from "@tanstack/react-query";

const statusOf = (error: unknown): unknown =>
  (error as { readonly status?: unknown } | null)?.status;

/** 고쳐 묻지 않으면 답이 같다(4xx). 너무 잦다는 답(429)과 늦었다는 답(408)은 다시 물어볼 만하다. */
function isRefused(error: unknown): boolean {
  const status = statusOf(error);
  return (
    typeof status === "number" && status >= 400 && status < 500 && ![408, 429].includes(status)
  );
}

/** 이미 오래 기다린 것은 다시 기다리지 않고 못 읽었다고 말한다. */
const isWaitedLong = (error: unknown): boolean =>
  statusOf(error) === 504 || (error instanceof DOMException && error.name === "TimeoutError");

/**
 * 두 웹이 읽고 보내는 것을 맡는 것. 읽지 못하면 한 번 더 읽는다. `keptMs`: 읽은 것을 이만큼은 다시 묻지 않고 보인다.
 *
 * `networkMode`: 처음 값(`online`)은 인터넷이 끊긴 동안 실패하지 않고 멈춰 있어, 화면이 끝없이 도는 표시로 남는다.
 * 바로 실패를 말하고, 이어지면 다시 읽는다.
 */
export const clientKeeping = (keptMs: number): QueryClient =>
  new QueryClient({
    defaultOptions: {
      queries: {
        staleTime: keptMs,
        refetchOnWindowFocus: false,
        retry: (failures, error) => failures < 1 && !isRefused(error) && !isWaitedLong(error),
        networkMode: "always",
        refetchOnReconnect: true,
      },
      mutations: { networkMode: "always" },
    },
  });
