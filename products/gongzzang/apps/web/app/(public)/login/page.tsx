import { Button, Input, Label } from "@gongzzang/ui";
import { getTranslations } from "next-intl/server";
import { signInStep } from "@/lib/auth/sign-in";
import { API, ROUTES } from "@/lib/routes";

const FAILURES = [
  "wrong",
  "locked",
  "left",
  "gone",
  "refused",
  "idp",
  "needs_email",
  "unavailable",
] as const;
type Failure = (typeof FAILURES)[number];

function failure(value: string | undefined): Failure | null {
  return FAILURES.find((known) => known === value) ?? null;
}

/**
 * 로그인. Zitadel 은 회원 앱의 로그인을 이 화면으로 보내요(`?authRequest=`): 여기서 아이디·비밀번호나 소셜 로그인으로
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
    <form action={API.auth.login} method="POST" className="w-full">
      <input type="hidden" name="returnTo" value={returnTo} />
      <Button type="submit" size="lg" className="w-full">
        {authRequest ? t("restart") : t("loginButton")}
      </Button>
    </form>
  );

  let shown = failure(params.error);
  let idps: readonly { readonly id: string; readonly name: string }[] = [];
  if (authRequest) {
    const options = await signInStep("options", { auth_request: authRequest });
    if (options.status === 200) idps = options.body.idps ?? [];
    else shown = failure(options.body.code) ?? "unavailable";
  }
  // A request that is over or not ours has nothing to finish: only starting again helps.
  const finished =
    shown === "gone" || shown === "refused" || (authRequest && shown === "unavailable");

  return (
    <main className="mx-auto flex min-h-screen max-w-md flex-col items-center justify-center gap-6 p-8">
      <h1 className="text-[length:var(--text-display-md)] font-semibold tracking-[var(--tracking-display-md)] text-[var(--color-ink)]">
        {t("title")}
      </h1>
      <p className="text-center text-[length:var(--text-body-md)] text-[var(--color-muted)]">
        {t("description")}
      </p>
      {shown && (
        <p role="alert" className="text-sm text-[var(--color-error)]">
          {t(`failures.${shown}`)}
        </p>
      )}

      {!authRequest || finished ? (
        start
      ) : (
        <>
          <form action={API.auth.signIn} method="POST" className="flex w-full flex-col gap-4">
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
            <Button type="submit" size="lg" className="w-full">
              {t("submit")}
            </Button>
          </form>
          {idps.length > 0 && (
            <section className="flex w-full flex-col gap-3" aria-label={t("orWith")}>
              <p className="text-center text-sm text-[var(--color-muted)]">{t("orWith")}</p>
              {idps.map((idp) => (
                <form key={idp.id} action={API.auth.signInIdp} method="POST" className="w-full">
                  <input type="hidden" name="authRequest" value={authRequest} />
                  <input type="hidden" name="idpId" value={idp.id} />
                  <Button type="submit" size="lg" variant="secondary" className="w-full">
                    {t("withProvider", { name: idp.name })}
                  </Button>
                </form>
              ))}
            </section>
          )}
        </>
      )}
    </main>
  );
}
