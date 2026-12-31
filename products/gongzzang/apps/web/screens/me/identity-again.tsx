/** @jsxImportSource @perfectory/ui */
"use client";

import { meOptions } from "@perfectory/platform/member/query";
import { Button, type PanelProps } from "@perfectory/ui";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useRouter } from "next/navigation";
import { useLogOut } from "@/lib/auth/log-out";
import { recordIdentity, verifyMe } from "@/lib/data/membership";
import gateIdentityWords from "@/lib/i18n/messages/gate-identity.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { identityToken } from "@/lib/members/identity";
import { ROUTES } from "@/lib/routes";

const useTranslations = translationsFrom(gateIdentityWords);

/** 이름이나 번호가 바뀐 회원의 본인인증. 다른 회원의 로그인이었으면 다시 로그인해야 해요. */
export function useIdentityAgain(onDone: () => void): {
  readonly verify: () => void;
  readonly busy: boolean;
  readonly error: unknown;
  readonly ask: PanelProps["ask"];
} {
  const t = useTranslations("gate.linked");
  const { sending, logOut } = useLogOut();
  const router = useRouter();
  const mine = useQuery(meOptions());
  const record = useMutation({
    mutationFn: async (verification: Promise<string | null>) =>
      recordIdentity(await identityToken(verification)),
    onSuccess: async (result) => {
      if (result === "linked") return;
      await mine.refetch();
      // 머리의 이름도 다시 읽어요.
      router.refresh();
      onDone();
    },
  });
  return {
    // 본인인증 창은 누른 그 자리에서 열어야 브라우저가 막지 않아요.
    verify: () => record.isPending || record.mutate(verifyMe()),
    busy: record.isPending,
    error: record.error,
    ask:
      record.data === "linked"
        ? {
            title: t("title"),
            description: t("what"),
            onClose: record.reset,
            children: (
              <Button block size="l" loading={sending} onPress={() => logOut(ROUTES.me.index)}>
                {t("again")}
              </Button>
            ),
          }
        : undefined,
  };
}
