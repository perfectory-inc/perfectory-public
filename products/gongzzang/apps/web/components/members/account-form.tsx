"use client";

import { Button, Field, Input } from "@gongzzang/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import Link from "next/link";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useRef, useState } from "react";
import { useRefusal } from "@/components/members/refused";
import { refusalOf } from "@/lib/api/refusal";
import { type Account, findAccount, setSignIn, startAccountIdentity } from "@/lib/auth/account";
import { identityRefusal, identityToken, verifyIdentity } from "@/lib/members/identity";
import { type ConsentAction, requiredAllChosen } from "@/lib/members/membership";
import { ROUTES } from "@/lib/routes";
import { TermsChoice } from "./terms-choice";

/**
 * 본인인증하면 그 사람의 계정을 찾고, 로그인할 이메일과 비밀번호를 정해요. `terms` 를 주면 가입이라 약관을 먼저 묻고,
 * 이미 회원인 사람은 가입한 계정이 나와요.
 */
export function AccountForm({
  terms,
}: {
  readonly terms: ConsentAction | null;
}): React.ReactElement {
  const t = useTranslations("account");
  const router = useRouter();
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set());
  const [expired, setExpired] = useState<unknown>(null);
  const find = useMutation({
    mutationFn: async (verification: Promise<string | null>) => {
      const asked = terms && [...terms.required, ...terms.offered].map((each) => each.terms_id);
      return findAccount(
        await identityToken(verification),
        asked?.filter((id) => chosen.has(id)),
      );
    },
    onMutate: () => setExpired(null),
    // The terms changed in between: the page reads the ones that stand now.
    onError: (error) => {
      if (/^consent_/.test(String(refusalOf(error).code))) router.refresh();
    },
  });

  if (find.data) {
    const again = (error: unknown) => {
      setExpired(error);
      find.reset();
    };
    return <SignInFields account={find.data} onExpired={again} />;
  }
  if (terms && !terms.published) {
    return (
      <p role="status" className="text-sm text-muted">
        {t("unpublished")}
      </p>
    );
  }
  return (
    <form
      onSubmit={(event: FormEvent) => {
        event.preventDefault();
        // The verification window opens in the click itself, or the browser blocks it.
        find.mutate(verifyIdentity(startAccountIdentity));
      }}
      className="flex flex-col gap-6"
      noValidate
    >
      {terms && <TermsChoice terms={terms} chosen={chosen} onChange={setChosen} />}
      <Failure of={find.error ?? expired} />
      <Button
        type="submit"
        disabled={find.isPending || (terms !== null && !requiredAllChosen(terms, chosen))}
      >
        {t(terms ? "join.submit" : "find.submit")}
      </Button>
      {!terms && (
        <Link href={ROUTES.loginJoin as Route} className="text-sm text-muted underline">
          {t("join.link")}
        </Link>
      )}
    </form>
  );
}

/** 찾은 계정의 이메일과 새 비밀번호. 증거의 10분이 지났으면 `onExpired` 로 다시 인증해요. */
function SignInFields({
  account,
  onExpired,
}: {
  readonly account: Account;
  readonly onExpired: (error: unknown) => void;
}): React.ReactElement {
  const t = useTranslations("account");
  const [email, setEmail] = useState(account.email ?? "");
  const [password, setPassword] = useState("");
  const passwordInput = useRef<HTMLInputElement>(null);
  const refusal = useRefusal();
  const set = useMutation({
    mutationFn: () => setSignIn(account.proof, email.trim(), password),
    onError: (error) => {
      if (refusalOf(error).code === "identity_refused") onExpired(error);
      if (isOfPassword(error)) passwordInput.current?.focus();
    },
  });
  const passwordError = isOfPassword(set.error) ? refusal(set.error, t("rule")) : undefined;

  if (set.isSuccess) {
    return (
      <div className="flex flex-col gap-4">
        <p role="status" className="text-body-md text-ink">
          {t("done")}
        </p>
        <Button asChild>
          <Link href={ROUTES.login}>{t("signIn")}</Link>
        </Button>
      </div>
    );
  }
  return (
    <form
      onSubmit={(event: FormEvent) => {
        event.preventDefault();
        set.mutate();
      }}
      className="flex flex-col gap-4"
      noValidate
    >
      <p role="status" className="text-body-sm text-ink">
        {account.email ? t("found", { email: account.email }) : t("none")}
      </p>
      {account.email && (
        <Link href={ROUTES.login} className="text-sm text-muted underline">
          {t("signIn")}
        </Link>
      )}
      <Field id="account-email" label={t("email")} hint={t("emailHint")}>
        {(control) => (
          <Input
            {...control}
            type="email"
            autoComplete="username"
            maxLength={254}
            value={email}
            onChange={(event) => setEmail(event.target.value)}
          />
        )}
      </Field>
      <Field
        id="account-password"
        label={t("password")}
        hint={passwordError ? undefined : t("rule")}
        error={passwordError}
      >
        {(control) => (
          <Input
            {...control}
            ref={passwordInput}
            type="password"
            autoComplete="new-password"
            value={password}
            onChange={(event) => setPassword(event.target.value)}
          />
        )}
      </Field>
      {!passwordError && <Failure of={set.error} />}
      <Button type="submit" disabled={set.isPending || !email.trim() || !password}>
        {t("submit")}
      </Button>
    </form>
  );
}

/** 비밀번호 칸 아래에서 말할 거절인지. */
function isOfPassword(error: unknown): boolean {
  return /^password_/.test(String(refusalOf(error).code));
}

function Failure({ of: error }: { readonly of: unknown }): React.ReactNode {
  const t = useTranslations("account");
  const tIdentity = useTranslations("identity");
  const refusal = useRefusal();
  if (!error) return null;
  const stopped = identityRefusal(error);
  return (
    <p role="alert" className="text-sm text-error">
      {stopped ? tIdentity(stopped) : refusal(error, t("error"))}
    </p>
  );
}
