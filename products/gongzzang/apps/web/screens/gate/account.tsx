/** @jsxImportSource @perfectory/ui */
"use client";

import type { Account, ConsentAction } from "@perfectory/platform/member";
import { Alert, Button, Form, Stack, TextButton, TextField } from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import { useRouter } from "next/navigation";
import { useMemo, useState } from "react";
import { refusalOf } from "@/lib/api/refusal";
import { findAccount, setSignIn, startAccountIdentity } from "@/lib/auth/account";
import { chosenOf } from "@/lib/data/membership";
import { usePostPage } from "@/lib/http/post-page";
import gateLoginWords from "@/lib/i18n/messages/gate-login.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { identityToken, verifyIdentity } from "@/lib/members/identity";
import { useRefusal } from "@/lib/members/use-refusal";
import { API, ROUTES } from "@/lib/routes";
import { Inquiry } from "../inquiry";
import { Agree } from "./agree";
import { Head } from "./head";
import { withReturn } from "./login";
import { NotReady, Unpublished } from "./not-ready";
import { Failure } from "./pieces";

const useTranslations = translationsFrom(gateLoginWords);

const codeOf = (error: unknown) => String(refusalOf(error).code);

/**
 * 본인인증한 사람이 로그인할 이메일과 비밀번호를 정해요. 가입(`joining`)이면 약관을 먼저 묻고, 이미 회원이면 그 회원의
 * 이메일이 나와요.
 */
export function AccountScreen({
  terms,
  joining,
  returnTo,
}: {
  readonly terms: ConsentAction;
  readonly joining: boolean;
  readonly returnTo: string;
}): React.ReactElement {
  const t = useTranslations("gate.account");
  const router = useRouter();
  const [on, setOn] = useState<ReadonlySet<string>>(new Set());
  const [expired, setExpired] = useState<unknown>(null);
  const find = useMutation({
    mutationFn: async (verification: Promise<string | null>) =>
      findAccount(await identityToken(verification), joining ? chosenOf(terms, on) : undefined),
    onMutate: () => setExpired(null),
    onError: (error) => {
      // 그사이 판이 바뀌었으면 지금의 판을 다시 읽어 물어요.
      if (codeOf(error).startsWith("consent_")) router.refresh();
    },
  });

  if (find.data) {
    return (
      <SignInFields
        account={find.data}
        returnTo={returnTo}
        onExpired={(error) => {
          setExpired(error);
          find.reset();
        }}
      />
    );
  }
  if (!terms.identity_ready) return <NotReady />;
  if (joining && !terms.published) return <Unpublished />;
  const failure = <Failure of={find.error ?? expired} fallback={t("failed")} />;
  // 본인인증 창은 누른 그 자리에서 열어야 브라우저가 막지 않아요.
  const verify = () => find.mutate(verifyIdentity(startAccountIdentity));
  const toLogin = (
    <TextButton size="body-small" color="neutral" href={withReturn(ROUTES.login, returnTo)}>
      {t("toLogin")}
    </TextButton>
  );
  if (!joining) {
    return (
      <>
        <Head title={t("find.title")} description={t("find.what")} asset={{ icon: "phone" }} />
        {failure}
        <Button block size="l" loading={find.isPending} onPress={verify}>
          {t("verify")}
        </Button>
        <Stack row between>
          {toLogin}
          <TextButton size="body-small" href={withReturn(ROUTES.loginJoin, returnTo)}>
            {t("join.link")}
          </TextButton>
        </Stack>
      </>
    );
  }
  return (
    <Form onSubmit={verify}>
      <Head title={t("join.title")} description={t("join.what")} />
      <Agree terms={terms} on={on} onChange={setOn} />
      {failure}
      <Button block size="l" type="submit" loading={find.isPending}>
        {t("join.submit")}
      </Button>
      {toLogin}
    </Form>
  );
}

/** 찾은 계정의 이메일과 새 비밀번호. 본인인증의 증거가 끝났으면 `onExpired` 로 다시 인증해요. */
function SignInFields({
  account,
  returnTo,
  onExpired,
}: {
  readonly account: Account;
  readonly returnTo: string;
  readonly onExpired: (error: unknown) => void;
}): React.ReactElement {
  const t = useTranslations("gate.account");
  const refusal = useRefusal();
  const { sending, post } = usePostPage();
  const [email, setEmail] = useState(account.email ?? "");
  const [password, setPassword] = useState("");
  const set = useMutation({
    mutationFn: () => setSignIn(account.proof, email.trim(), password),
    onError: (error) => {
      if (codeOf(error) === "identity_refused") onExpired(error);
    },
  });
  const [field] = /^(password|email)_/.exec(codeOf(set.error)) ?? [];
  const errors = useMemo(
    () => (field ? { [field.slice(0, -1)]: refusal(set.error, "") } : undefined),
    [field, set.error, refusal],
  );
  const taken = codeOf(set.error) === "email_taken";
  const logIn = () => post(API.auth.login, { returnTo });

  if (set.isSuccess) {
    return (
      <>
        <Head title={t("done.title")} description={t("done.what")} asset={{ icon: "check" }} />
        <Button block size="l" loading={sending} onPress={logIn}>
          {t("logIn")}
        </Button>
      </>
    );
  }
  return (
    <Form onSubmit={() => set.mutate()} {...(errors && { errors })}>
      <Alert icon="check" color="blue">
        {t("verified")}
      </Alert>
      <Head
        title={t(account.email ? "found.title" : "fresh.title")}
        description={account.email ? t("found.what", { email: account.email }) : undefined}
      />
      <Stack gap="16">
        <TextField
          size="l"
          name="email"
          inputMode="email"
          autoComplete="username"
          label={t("email")}
          help={t("emailHelp")}
          maxLength={254}
          value={email}
          onChange={setEmail}
          required
        />
        {taken && <Alert title={t("taken.title")}>{t("taken.what")}</Alert>}
        <TextField
          size="l"
          secret
          name="password"
          autoComplete="new-password"
          label={t(account.email ? "newPassword" : "password")}
          help={t("rule")}
          value={password}
          onChange={setPassword}
          required
        />
      </Stack>
      {!field && <Failure of={set.error} fallback={t("failed")} />}
      <Button block size="l" type="submit" loading={set.isPending}>
        {t("submit")}
      </Button>
      {(taken || account.email) && (
        <Stack row gap="16">
          <TextButton size="body-small" onPress={logIn}>
            {t("logIn")}
          </TextButton>
          {taken && <Inquiry />}
        </Stack>
      )}
    </Form>
  );
}
