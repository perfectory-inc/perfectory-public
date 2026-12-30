/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, ConfirmDialog, Result } from "@perfectory/ui";
import { useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { createContext, type ReactNode, useContext, useEffect, useState } from "react";
import { isSignedOut, refusalOf } from "@/lib/api/refusal";
import { usePostPage } from "@/lib/http/post-page";
import { API, ROUTES } from "@/lib/routes";
import { useSignedIn } from "@/lib/session/signed-in";
import { toAnswer } from "@/lib/url";

const AskToJoin = createContext<() => void>(() => {});

/** 로그인했지만 아직 가입을 마치지 않아 거절됐어요. */
export const isNotMember = (error: unknown): boolean => refusalOf(error).code === "not_a_member";

/** 가입하러 가요. 마치면 보던 화면으로 돌아와요. */
function useToJoin(): () => void {
  const router = useRouter();
  return () => router.push(toAnswer(ROUTES.signUp, here()) as Route);
}

const here = () => `${window.location.pathname}${window.location.search}`;

/** 가입을 마쳐야 하는 일을 눌렀을 때 물어요. */
export const useAskToJoin = (): (() => void) => useContext(AskToJoin);

/**
 * 틀은 가입 전인 사람을 가입 화면으로 보내지만, 회원 서비스가 답하지 않은 동안에는 화면을 그냥 열어요. 그 사람이 하려던
 * 일이 거절되면 어느 화면에서든 여기서 가입하러 갈지 물어요.
 *
 * 다른 창이나 기기에서 로그아웃해 이 창의 로그인이 끝났을 때도 여기서 말해요. 누른 일이면 다시 로그인할지 묻고, 읽는
 * 일이면 틀을 다시 읽어 로그인하지 않은 화면을 보여요.
 */
export function JoinFirst({ children }: { readonly children: ReactNode }): React.ReactElement {
  const t = useTranslations("frame.join");
  const client = useQueryClient();
  const signedIn = useSignedIn();
  const toJoin = useToJoin();
  const [asking, setAsking] = useState(false);
  const [ask] = useState(() => () => setAsking(true));
  useEffect(
    () =>
      client.getMutationCache().subscribe((event) => {
        if (event.type !== "updated" || event.action.type !== "error") return;
        if (isNotMember(event.action.error)) ask();
      }),
    [client, ask],
  );
  return (
    <AskToJoin value={ask}>
      {children}
      <ConfirmDialog
        open={asking}
        onClose={() => setAsking(false)}
        title={t("title")}
        description={t("what")}
        confirm={t("go")}
        onConfirm={toJoin}
        cancel={t("close")}
      />
      {signedIn && <SignInAgain />}
    </AskToJoin>
  );
}

/** 로그인이 끝난 창에. */
function SignInAgain(): React.ReactElement {
  const t = useTranslations("frame.signedOut");
  const client = useQueryClient();
  const router = useRouter();
  const { sending, post } = usePostPage();
  const [asking, setAsking] = useState(false);
  useEffect(() => {
    let reread = false;
    const stops = [
      client.getMutationCache().subscribe((event) => {
        if (event.type !== "updated" || event.action.type !== "error") return;
        if (!isSignedOut(event.action.error)) return;
        // 묻는 동안 화면이 로그인하지 않은 것으로 바뀌면 물음도 적던 것도 사라져요.
        reread = true;
        setAsking(true);
      }),
      client.getQueryCache().subscribe((event) => {
        if (event.type !== "updated" || event.action.type !== "error") return;
        // 배지는 되풀이해 읽어요: 틀은 한 번만 다시 읽어요.
        if (reread || !isSignedOut(event.action.error)) return;
        reread = true;
        router.refresh();
      }),
    ];
    return () => {
      for (const stop of stops) stop();
    };
  }, [client, router]);
  return (
    <ConfirmDialog
      open={asking}
      onClose={() => setAsking(false)}
      title={t("title")}
      description={t("what")}
      confirm={t("go")}
      loading={sending}
      onConfirm={() => post(API.auth.login, { returnTo: here() })}
      cancel={t("close")}
    />
  );
}

/** 가입을 마쳐야 볼 수 있는 자리에. */
export function JoinInstead(): React.ReactElement {
  const t = useTranslations("frame.join");
  const toJoin = useToJoin();
  return (
    <Result
      title={t("title")}
      description={t("what")}
      action={<Button onPress={toJoin}>{t("go")}</Button>}
    />
  );
}
