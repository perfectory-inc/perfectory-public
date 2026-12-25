import ky, { type KyInstance } from "ky";
import { createServerApi } from "@/lib/api";
import { type Member, members, renewed } from "./members";

/**
 * 회원의 토큰으로 서버에서 API 를 부르는 한 길. 401 이면 만료가 남았어도 받는 쪽이 그 토큰을 받지 않는 것이라
 * (발급자·서명 열쇠·audience 가 바뀌었거나 거부됨) 새 토큰으로 한 번만 다시 보낸다. 그래도 401 이면 세션을 끝낸다:
 * 남겨 두면 화면은 로그인한 모양인데 부르는 것마다 실패한다.
 */
export function createMemberApi(member: Member): KyInstance {
  const first = `Bearer ${member.session.accessToken}`;
  return createServerApi(first).extend({
    hooks: {
      afterResponse: [
        async ({ request, response }) => {
          if (response.status !== 401) return;
          if (request.headers.get("Authorization") !== first) {
            await members.end(member.cookie);
            return;
          }
          const fresh = await renewed(member);
          if (!fresh) return;
          const headers = new Headers(request.headers);
          headers.set("Authorization", `Bearer ${fresh.session.accessToken}`);
          return ky.retry({
            request: new Request(request, { headers }),
            delay: 0,
            code: "TOKEN_REFRESHED",
          });
        },
      ],
    },
  });
}
