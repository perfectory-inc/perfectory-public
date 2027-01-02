/** 공개 자료의 답을 기다리는 가장 긴 시간. 브라우저는 스스로 그만두지 않아, 안 정하면 화면이 끝없이 기다려요. */
const WAIT_MS = 15_000;

/** 공개 자료가 답은 했지만 주지 않았어요. `status` 가 503이면 아직 없는 것이고, 없다는 답이 아니에요. */
export class ReadError extends Error {
  constructor(
    what: string,
    readonly status: number,
  ) {
    super(`${what} failed: ${status}`);
  }
}

/** 공개 자료를 읽어요. 오래 답이 없으면 `TimeoutError` 로 끝나요. */
export function publicRead(address: RequestInfo | URL, init: RequestInit = {}): Promise<Response> {
  const late = AbortSignal.timeout(WAIT_MS);
  // 조금 옛 브라우저에는 `any` 가 없어요: 거기서는 부른 쪽의 신호만 따라요.
  const both = init.signal && (AbortSignal.any?.([init.signal, late]) ?? init.signal);
  return fetch(address, { ...init, signal: both ?? late });
}
