/** @jsxImportSource @perfectory/ui */
"use client";

import { IconButton, toast } from "@perfectory/ui";
import { useInterest } from "@/lib/data/interests";
import { usePostPage } from "@/lib/http/post-page";
import findCardWords from "@/lib/i18n/messages/find-card.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { API } from "@/lib/routes";
import { useSignedIn } from "@/lib/session/signed-in";
import { isNotMember, useAskToJoin } from "../frame/join-first";

const useTranslations = translationsFrom(findCardWords);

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
  const kept = useInterest({ target_kind: TARGETS[of], target_id: id });
  const { on, toggle } = kept;
  const notMember = isNotMember(kept.error);
  const readAgain = notMember ? undefined : kept.readAgain;
  const press = () => {
    const { pathname, search } = window.location;
    if (!signedIn) return post(API.auth.login, { returnTo: `${pathname}${search}` });
    if (notMember) return askToJoin();
    if (readAgain) return void readAgain();
    if (on === undefined) return;
    toggle.mutate(!on, {
      onSuccess: () => toast(t(on ? "removed" : "kept")),
      onError: () => toast(t("failed"), { done: false }),
    });
  };
  return (
    <IconButton
      icon={readAgain ? "refresh" : "heart"}
      label={t(readAgain ? "again" : "keep")}
      {...(foot && { size: "l", variant: "weak" })}
      {...(!head && !foot && { size: "s", ...(of === "listing" && { variant: "float" }) })}
      {...(!readAgain && { on: on ?? false })}
      onPress={press}
    />
  );
}
