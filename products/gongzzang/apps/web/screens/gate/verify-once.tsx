/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, List, ListRow } from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { refusalOf } from "@/lib/api/refusal";
import { comeBack, recordIdentity, verifyMe } from "@/lib/data/membership";
import gateLoginWords from "@/lib/i18n/messages/gate-login.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { identityToken } from "@/lib/members/identity";
import { Head, LookAround } from "./head";
import { Failure, Linked, LogOut } from "./pieces";

const useTranslations = translationsFrom(gateLoginWords);

/** 한 번 본인인증하고 `next` 로. 다른 회원의 로그인이었으면 그 회원에 이어졌다고 말해요. */
function useVerified(record: (token: string) => ReturnType<typeof recordIdentity>, next: string) {
  const router = useRouter();
  const verified = useMutation({
    mutationFn: async (verification: Promise<string | null>) =>
      record(await identityToken(verification)),
    onSuccess: (result) => {
      if (result === "linked") return;
      router.replace(next as Route);
      router.refresh();
    },
  });
  return {
    linked: verified.data === "linked",
    error: verified.error,
    code: refusalOf(verified.error).code,
    loading: verified.isPending || verified.isSuccess,
    // 본인인증 창은 누른 그 자리에서 열어야 브라우저가 막지 않아요.
    verify: () => verified.mutate(verifyMe()),
  };
}

/** 옛 공짱에서 본인인증 없이 온 회원의 한 번뿐인 본인인증. */
export function VerifyOnce({ next }: { readonly next: string }): React.ReactElement {
  const t = useTranslations("gate.once");
  const { linked, error, loading, verify } = useVerified(recordIdentity, next);
  if (linked) return <Linked next={next} />;
  return (
    <>
      <Head title={t("title")} description={t("what")} asset={{ icon: "phone" }} />
      <Failure of={error} fallback={t("failed")} />
      <Button block size="l" loading={loading} onPress={verify}>
        {t("submit")}
      </Button>
      <LogOut />
    </>
  );
}

/** 탈퇴한 회원이 지난 정보를 지우기 전에 본인인증하고 돌아와요. */
export function ComeBack({
  until,
  next,
}: {
  /** 이날까지 돌아올 수 있어요. 지우기 시작했으면 없어요. */
  readonly until: string | null;
  readonly next: string;
}): React.ReactElement {
  const t = useTranslations("gate.comeBack");
  const { linked, error, code, loading, verify } = useVerified(comeBack, next);
  if (linked) return <Linked next={next} />;
  if (code === "erasing" || !until) {
    return (
      <>
        <Head
          title={t("erasing.title")}
          description={t("erasing.what")}
          asset={{ icon: "warning", color: "grey" }}
        />
        <LookAround />
        <LogOut />
      </>
    );
  }
  const other = code === "identity_mismatch";
  return (
    <>
      <Head
        title={t(other ? "other.title" : "title")}
        description={other ? t("other.what") : t("what", { day: until })}
        asset={{ icon: "person", color: other ? "grey" : "blue" }}
      />
      {!other && (
        <>
          <List look="plain">
            <ListRow icon="heart" title={t("kept")} />
            <ListRow icon="sell" title={t("listings")} note={t("listingsNote")} />
            <ListRow icon="document" title={t("seal")} note={t("sealNote")} />
          </List>
          <Failure of={error} fallback={t("failed")} />
        </>
      )}
      <Button block size="l" loading={loading} onPress={verify}>
        {t(other ? "other.again" : "submit")}
      </Button>
      <LogOut />
    </>
  );
}
