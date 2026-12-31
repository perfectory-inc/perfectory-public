/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, ConfirmDialog, Result } from "@perfectory/ui";
import { useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { createContext, type ReactNode, useContext, useEffect, useState } from "react";
import { refusalOf } from "@/lib/api/refusal";
import frameWords from "@/lib/i18n/messages/frame.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { toAnswer } from "@/lib/url";

const useTranslations = translationsFrom(frameWords);

const AskToJoin = createContext<() => void>(() => {});

/** 로그인했지만 아직 가입을 마치지 않아 거절됐어요. */
export const isNotMember = (error: unknown): boolean => refusalOf(error).code === "not_a_member";

/** 가입하러 가요. 마치면 보던 화면으로 돌아와요. */
function useToJoin(): () => void {
  const router = useRouter();
  return () => {
    const { pathname, search } = window.location;
    router.push(toAnswer(ROUTES.signUp, `${pathname}${search}`) as Route);
  };
}

/** 가입을 마쳐야 하는 일을 눌렀을 때 물어요. */
export const useAskToJoin = (): (() => void) => useContext(AskToJoin);

/**
 * 틀은 가입 전인 사람을 가입 화면으로 보내지만, 회원 서비스가 답하지 않은 동안에는 화면을 그냥 열어요. 그 사람이 하려던
 * 일이 거절되면 어느 화면에서든 여기서 가입하러 갈지 물어요.
 */
export function JoinFirst({ children }: { readonly children: ReactNode }): React.ReactElement {
  const t = useTranslations("frame.join");
  const client = useQueryClient();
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
    </AskToJoin>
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
