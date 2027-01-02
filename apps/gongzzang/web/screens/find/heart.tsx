/** @jsxImportSource @perfectory/ui */
"use client";

import { IconButton, toast } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { notDone } from "@/lib/api/not-done";
import { isNotMember } from "@/lib/api/refusal";
import { useInterest } from "@/lib/data/interests";
import { usePostPage } from "@/lib/http/post-page";
import { API } from "@/lib/routes";
import { useSignedIn } from "@/lib/session/signed-in";
import { useAskToJoin } from "../frame/join-first";

type Shown = {
  readonly icon: "heart" | "refresh";
  readonly label: string;
  readonly on?: boolean;
  readonly onPress: () => void;
};

export const TARGETS = { listing: "listing", complex: "industrial_complex" } as const;

/** 매물과 산업단지의 하트: 카드에서는 떠 있고, 판의 머리에서는 다른 단추와 같아요. 로그인하지 않았으면 로그인하고 이 화면으로 돌아와요. */
export function Heart({
  of,
  id,
  head = false,
  foot = false,
}: {
  readonly of: keyof typeof TARGETS;
  readonly id: string;
  readonly head?: boolean;
  /** 판의 아래에서 큰 단추 옆에 서요. */
  readonly foot?: boolean;
}): React.ReactElement {
  const t = useTranslations(`find.heart.${of}`);
  const signedIn = useSignedIn();
  const { post } = usePostPage();
  const askToJoin = useAskToJoin();
  const { on: kept, toggle } = useInterest({ target_kind: TARGETS[of], target_id: id });
  const login = () => {
    const { pathname, search } = window.location;
    post(API.auth.login, { returnTo: `${pathname}${search}` });
  };
  const turn = (on: boolean) =>
    toggle.mutate(!on, {
      onSuccess: () => toast(t(on ? "removed" : "kept")),
      onError: (error) => toast(notDone(error, t("failed")), { done: false }),
    });
  const heart = (on: boolean, onPress: () => void): Shown => ({
    icon: "heart",
    label: t("keep"),
    on,
    onPress,
  });
  return (
    <IconButton
      {...(foot && { size: "l", variant: "weak" })}
      {...(!head && !foot && { size: "s", ...(of === "listing" && { variant: "float" }) })}
      {...kept.match<Shown>({
        // 담았는지 알기 전에는 눌러도 바뀌지 않아요: 무엇을 뒤집을지 몰라요.
        waiting: () => heart(false, () => {}),
        lost: ({ error, again }) =>
          isNotMember(error)
            ? heart(false, askToJoin)
            : { icon: "refresh", label: t("again"), onPress: again },
        read: (on = false) => heart(on, signedIn ? () => turn(on) : login),
      })}
    />
  );
}
