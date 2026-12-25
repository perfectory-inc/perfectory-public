/** 로그아웃을 회원 서비스의 접속 기록에 남겨요. 로그인은 회원 서비스가 스스로 남겨요. server-only (BFF). */

import { SERVICE_ORIGIN, sendAsWeb } from "@/lib/platform/server";

/** 세션을 끝낸 뒤에 불러요. 남기지 못해도 로그아웃은 끝난 거라, 던지지 않고 로그에만 적어요. */
export async function recordSignOut(sub: string): Promise<void> {
  const failed = await sendAsWeb(`${SERVICE_ORIGIN.member}/v1/sign-out`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ sub }),
  }).then(
    (res) => (res.ok ? null : `HTTP ${res.status}`),
    (err: unknown) => String(err),
  );
  if (failed) console.warn("[auth] the sign-out was not recorded:", failed);
}
