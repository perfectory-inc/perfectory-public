/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert, Button, Divider, Form, Stack, TextButton, TextField } from "@perfectory/ui";
import { useEffect, useMemo, useRef, useState } from "react";
import { usePostPage } from "@/lib/http/post-page";
import gateLoginWords from "@/lib/i18n/messages/gate-login.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import { API, ROUTES } from "@/lib/routes";
import { SOCIAL_LOGOS, SocialButton } from "@/parts/social-button";
import { Inquiry } from "../inquiry";
import { Head } from "./head";
import type { LoginFailure } from "./login-failures";

const useTranslations = translationsFrom(gateLoginWords);

/** 끝났거나 우리 것이 아닌 로그인: 처음부터 다시 하는 것만 도움이 돼요. */
const OVER: readonly (LoginFailure | null)[] = ["gone", "refused", "unavailable", "internal"];

/**
 * 로그인. 요청(`authRequest`)이 있으면 이메일과 비밀번호를 받고, 없으면 로그인 서버에 요청을 받으러 바로 다녀와요.
 */
export function Login({
  authRequest,
  returnTo,
  failure,
  idps,
}: {
  readonly authRequest: string | null;
  readonly returnTo: string;
  readonly failure: LoginFailure | null;
  readonly idps: readonly { readonly id: string; readonly name: string }[];
}): React.ReactElement {
  const t = useTranslations("gate.login");
  const { sending, post } = usePostPage();
  const [loginName, setLoginName] = useState("");
  const [password, setPassword] = useState("");
  const asking = authRequest !== null && !OVER.includes(failure);
  const start = () => post(API.auth.login, { returnTo });

  // 로그인 서버는 기관의 이름을 영어로 줘요.
  const inKorean = (name: string) => wordOf(t, `korean.${name.toLowerCase()}`) ?? name;

  const socials = idps.flatMap(({ id, name }) => {
    const logo = SOCIAL_LOGOS.get(name.toLowerCase());
    return logo ? [{ id, name, logo }] : [];
  });

  const started = useRef(asking || failure !== null);
  useEffect(() => {
    if (started.current) return;
    started.current = true;
    // 로그인 서버에서 「뒤로」로 온 사람을 다시 그리로 보내지 않아요.
    const [came] = performance.getEntriesByType("navigation") as PerformanceNavigationTiming[];
    if (came?.type !== "back_forward") start();
  });

  const errors = useMemo(
    () => (failure === "wrong" ? { password: t("wrong") } : undefined),
    [failure, t],
  );
  const head = <Head title={t("title")} description={t("back")} />;
  const said = failure && failure !== "wrong" && (
    <Alert color="red" icon="warning" title={t(`failed.${failure}.title`)}>
      {t(`failed.${failure}.what`)}
    </Alert>
  );
  const ways = (
    <Stack row between>
      <TextButton size="body-small" href={withReturn(ROUTES.loginJoin, returnTo)}>
        {t("join")}
      </TextButton>
      <TextButton
        size="body-small"
        color="neutral"
        href={withReturn(ROUTES.loginPassword, returnTo)}
      >
        {t("forgot")}
      </TextButton>
    </Stack>
  );
  if (!asking) {
    return (
      <>
        {head}
        {said}
        <Button block size="l" loading={sending} onPress={start}>
          {t(failure ? "again" : "submit")}
        </Button>
        {ways}
      </>
    );
  }
  return (
    <Form
      onSubmit={() => post(API.auth.signIn, { authRequest, loginName, password })}
      {...(errors && { errors })}
    >
      {head}
      {said}
      {failure === "locked" && <Inquiry />}
      {socials.length > 0 && (
        <>
          <Stack gap="8">
            {socials.map(({ id, name, logo }) => (
              <SocialButton
                key={id}
                name={name}
                logo={logo}
                onPress={() => post(API.auth.signInIdp, { authRequest, idpId: id })}
              >
                {t("with", { name: inKorean(name) })}
              </SocialButton>
            ))}
          </Stack>
          <Divider>{t("orEmail")}</Divider>
        </>
      )}
      <Stack gap="16">
        <TextField
          size="l"
          name="loginName"
          autoComplete="username"
          label={t("name")}
          value={loginName}
          onChange={setLoginName}
          required
        />
        <TextField
          size="l"
          secret
          name="password"
          autoComplete="current-password"
          label={t("password")}
          value={password}
          onChange={setPassword}
          required
        />
      </Stack>
      <Button block size="l" type="submit" loading={sending}>
        {t("submit")}
      </Button>
      {ways}
    </Form>
  );
}

/** 끝나면 돌아갈 곳을 들고 가요. */
export const withReturn = (path: string, returnTo: string): string =>
  `${path}?${new URLSearchParams({ returnTo })}`;
