/**
 * 본인인증(NICE): 회원 서비스가 본인인증 창 주소와 이 로그인에 봉인된 handle 을 주고, 창이 끝나 돌아오는 화면
 * (`ROUTES.identityReturn`)이 창의 거래 번호를 같은 브라우저의 이 화면에 알려요. 둘을 이은 "<handle>.<거래 번호>"
 * 가 가입과 본인인증 다시 하기에 보내는 결과 토큰이에요. 이름·CI 는 회원 서비스가 기관에 서버끼리 물어 받고, 웹은 보지 않아요.
 */

import { z } from "zod";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";
import { refusalOf } from "@/lib/api/refusal";
import { ROUTES } from "@/lib/routes";

/** 돌아온 화면이 거래 번호(없으면 null)를 알리는 채널. 창이 opener 를 잃어도(기관 화면의 COOP) 같은 출처면 닿아요. */
export const IDENTITY_RETURN_CHANNEL = "gongzzang:identity-return";

/** 회원 서비스가 handle 을 받는 시간(10분)과 같아요. 그 뒤의 거래 번호는 어차피 거절돼요. */
const FINISH_WITHIN_MS = 10 * 60 * 1000;

const WATCH_EVERY_MS = 500;

const StartedSchema = z.object({ auth_url: z.string().url(), handle: z.string().min(1) });

/** 창이 막혔어요(팝업 차단). */
export class IdentityWindowBlocked extends Error {}

/** 본인인증을 시작하는 요청: 창이 끝나고 돌아올 화면을 내면 창 주소와 handle 이 와요. */
type Start = (return_url: string) => Promise<unknown>;

const startSignedIn: Start = (return_url) =>
  apiProxyClient.identityVerification.postJson<unknown>({ json: { return_url } });

/**
 * 본인인증 창을 열고, 끝나면 결과 토큰을 줘요. 취소했거나 창을 닫았거나 10분 안에 끝나지 않으면 null.
 * 클릭 안에서 불러야 해요: 창은 브라우저가 막지 않도록 먼저 열고, 회원 서비스가 답하면 기관 주소로 보내요.
 */
export async function verifyIdentity(start: Start = startSignedIn): Promise<string | null> {
  const popup = window.open("about:blank", "identity-verification", "width=500,height=800");
  if (!popup) throw new IdentityWindowBlocked("identity verification window blocked");
  const channel = new BroadcastChannel(IDENTITY_RETURN_CHANNEL);
  try {
    const json = await start(new URL(ROUTES.identityReturn, window.location.origin).toString());
    const started = StartedSchema.parse(json);
    popup.location.href = started.auth_url;
    const id = await returned(channel, popup);
    return id === null ? null : `${started.handle}.${id}`;
  } catch (error) {
    popup.close();
    throw error;
  } finally {
    channel.close();
  }
}

/**
 * 돌아온 화면이 알린 거래 번호. 손으로 닫은 창도 알아봐요. `closed` 는 기관 화면이 opener 를 끊어도(COOP) true 라서
 * 초점으로 갈라요: 닫으면 초점이 이 화면으로 돌아오고, 끊기면 초점은 창에 남아요. 두 번 이어서 볼 때만 믿어요 —
 * 끝난 창은 스스로 닫히기 직전에 번호를 알리므로, 그 소식이 먼저 와요.
 */
function returned(channel: BroadcastChannel, popup: Window): Promise<string | null> {
  return new Promise((resolve) => {
    let closedHere = 0;
    let closedElsewhere = 0;
    const finish = (id: string | null) => {
      window.clearTimeout(timer);
      window.clearInterval(watch);
      resolve(id);
    };
    const timer = window.setTimeout(() => finish(null), FINISH_WITHIN_MS);
    const watch = window.setInterval(() => {
      if (!popup.closed) return;
      if (document.hasFocus()) closedHere += 1;
      else closedElsewhere += 1;
      if (closedElsewhere === 2) window.clearInterval(watch);
      else if (closedHere === 2) finish(null);
    }, WATCH_EVERY_MS);
    channel.onmessage = (event: MessageEvent<unknown>) =>
      finish(typeof event.data === "string" && event.data.length > 0 ? event.data : null);
  });
}

/** 본인인증이 끝나지 않았어요(창을 닫았거나 10분이 지났어요). */
export class IdentityNotFinished extends Error {}

/** 끝난 본인인증의 결과 토큰. 끝나지 않았으면 `IdentityNotFinished`. */
export async function identityToken(verification: Promise<string | null>): Promise<string> {
  const token = await verification;
  if (token === null) throw new IdentityNotFinished("identity verification not finished");
  return token;
}

/** 신청이 본인인증 때문에 거절됐는가: 남긴 이름이 없거나, 적은 이름이 본인인증한 이름과 달라요. */
export function needsIdentity(error: unknown): boolean {
  const { code } = refusalOf(error);
  return code === "not_verified" || code === "name_differs";
}

/** 본인인증 단계에서 멈춘 사유의 문구 열쇠, 그 단계가 아니면 null. */
export function identityRefusal(error: unknown): "blocked" | "unfinished" | null {
  if (error instanceof IdentityWindowBlocked) return "blocked";
  if (error instanceof IdentityNotFinished) return "unfinished";
  return null;
}
