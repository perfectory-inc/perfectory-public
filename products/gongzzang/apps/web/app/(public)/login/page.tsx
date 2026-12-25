import { Input, Label, PostForm } from "@gongzzang/ui";
import type { Route } from "next";
import Link from "next/link";
import { getTranslations } from "next-intl/server";
import { Inquiry } from "@/components/members/inquiry";
import { failureOf, signInStep } from "@/lib/auth/sign-in";
import { API, ROUTES } from "@/lib/routes";

const FAILURES = [
  "wrong",
  "locked",
  "resting",
  "gone",
  "refused",
  "idp",
  "unavailable",
  "internal",
] as const;
type Failure = (typeof FAILURES)[number];

function failure(value: string): Failure {
  return FAILURES.find((known) => known === value) ?? "internal";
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
  const t = await getTranslations("auth.login");
  const params = await searchParams;
  const returnTo = params.returnTo ?? ROUTES.profile;
  const authRequest = params.authRequest;

  const start = (
    <PostForm
      action={API.auth.login}
      className="w-full"
      submit={authRequest ? t("restart") : t("loginButton")}
      pending={t("pending")}
    >
      <input type="hidden" name="returnTo" value={returnTo} />
    </PostForm>
  );

  let shown = params.error ? failure(params.error) : null;
  let idps: readonly { readonly id: string; readonly name: string }[] = [];
  if (authRequest) {
    const options = await signInStep("options", { auth_request: authRequest });
    if (options.status === 200) idps = options.body.idps ?? [];
    else shown = failure(failureOf(options));
  }
  // A request that is over or not ours has nothing to finish: only starting again helps.
  const finished =
    shown === "gone" || shown === "refused" || shown === "unavailable" || shown === "internal";

  return (
    <main className="mx-auto flex min-h-screen max-w-md flex-col items-center justify-center gap-6 p-8">
      <h1 className="text-display-md font-semibold text-ink">{t("title")}</h1>
      <p className="text-center text-body-md text-muted">{t("description")}</p>
      {shown && (
        <p role="alert" className="text-sm text-error">
          {t(`failures.${shown}`)}
        </p>
      )}
      {shown === "locked" && <Inquiry />}

      {!authRequest || finished ? (
        start
      ) : (
        <>
          <PostForm
            action={API.auth.signIn}
            className="flex w-full flex-col gap-4"
            submit={t("submit")}
            pending={t("pending")}
          >
            <input type="hidden" name="authRequest" value={authRequest} />
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="login-name">{t("loginName")}</Label>
              <Input id="login-name" name="loginName" autoComplete="username" required />
            </div>
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="login-password">{t("password")}</Label>
              <Input
                id="login-password"
                name="password"
                type="password"
                autoComplete="current-password"
                required
              />
            </div>
          </PostForm>
          {idps.length > 0 && (
            <section className="flex w-full flex-col gap-3" aria-label={t("orWith")}>
              <p className="text-center text-sm text-muted">{t("orWith")}</p>
              {idps.map((idp) => (
                <PostForm
                  key={idp.id}
                  action={API.auth.signInIdp}
                  className="w-full"
                  variant="secondary"
                  submit={t("withProvider", { name: idp.name })}
                  pending={t("pending")}
                >
                  <input type="hidden" name="authRequest" value={authRequest} />
                  <input type="hidden" name="idpId" value={idp.id} />
                </PostForm>
              ))}
            </section>
          )}
        </>
      )}
      <nav className="flex w-full flex-col items-center gap-3 text-sm text-muted">
        <Link href={ROUTES.loginJoin as Route} className="underline">
          {t("signupButton")}
        </Link>
        <Link href={ROUTES.loginPassword as Route} className="underline">
          {t("forgot")}
        </Link>
      </nav>
    </main>
  );
}
