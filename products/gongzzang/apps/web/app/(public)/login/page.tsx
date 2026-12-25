import { cookies } from "next/headers";
import { failureOf, signInStep } from "@/lib/auth/sign-in";
import { AUTH_STATE_COOKIE_NAME, unsealAuthState } from "@/lib/session/cookie";
import { sanitizeReturnTo } from "@/lib/url";
import { Login } from "@/screens/gate/login";
import { LOGIN_FAILURES, type LoginFailure } from "@/screens/gate/login-failures";

const failure = (value: string): LoginFailure =>
  LOGIN_FAILURES.find((known) => known === value) ?? "internal";

/** 로그인 서버를 다녀온 주소에는 하던 곳이 없어요: 로그인을 시작할 때 봉인해 둔 것을 읽어요. */
async function startedFrom(): Promise<string | undefined> {
  const seal = (await cookies()).get(AUTH_STATE_COOKIE_NAME)?.value;
  return seal ? (await unsealAuthState(seal))?.return_to : undefined;
}

/**
 * 로그인. Zitadel 은 회원 앱의 로그인을 이 화면으로 보내요(`?authRequest=`): 여기서 이메일·비밀번호나 소셜 로그인으로
 * 사람을 확인하고, 회원 서비스가 Zitadel 에 그 요청을 끝내게 해요. 요청 없이 오면 로그인을 시작해요.
 */
export default async function LoginPage({
  searchParams,
}: {
  searchParams: Promise<{ returnTo?: string; authRequest?: string; error?: string }>;
}) {
  const { returnTo, authRequest, error } = await searchParams;
  const options = authRequest ? await signInStep("options", { auth_request: authRequest }) : null;
  const refused = options && options.status !== 200 ? failureOf(options) : error;
  return (
    <Login
      // 틀려서 다시 온 화면은 새 화면이에요: 잠근 단추와 적은 것이 남지 않아요.
      key={`${authRequest} ${refused}`}
      authRequest={authRequest ?? null}
      returnTo={sanitizeReturnTo(returnTo ?? (await startedFrom()))}
      failure={refused ? failure(refused) : null}
      idps={options?.body.idps ?? []}
    />
  );
}
