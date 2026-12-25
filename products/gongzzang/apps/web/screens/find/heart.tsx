/** @jsxImportSource @perfectory/ui */
"use client";

import { IconButton, toast } from "@perfectory/ui";
import { useTranslations } from "next-intl";
import { useInterest } from "@/lib/data/interests";
import { usePostPage } from "@/lib/http/post-page";
import { API } from "@/lib/routes";
import { useSignedIn } from "@/lib/session/signed-in";

/** 카드의 하트. 로그인하지 않았으면 로그인하고 이 화면으로 돌아와요. */
export function Heart({ listing }: { readonly listing: string }): React.ReactElement {
  const t = useTranslations("find.heart");
  const signedIn = useSignedIn();
  const { post } = usePostPage();
  const { on, readAgain, toggle } = useInterest({ target_kind: "listing", target_id: listing });
  const press = () => {
    const { pathname, search } = window.location;
    if (!signedIn) return post(API.auth.login, { returnTo: `${pathname}${search}` });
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
      size="s"
      variant="float"
      {...(!readAgain && { on: on ?? false })}
      onPress={press}
    />
  );
}
