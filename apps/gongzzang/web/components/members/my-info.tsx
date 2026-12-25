"use client";

import {
  Button,
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
  QueryState,
} from "@gongzzang/ui";
import { useMutation, useQuery } from "@tanstack/react-query";
import type { Route } from "next";
import Link from "next/link";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { fetchMyContact, leave, MY_CONTACT_KEY, signOutEverywhere } from "@/lib/members/my-info";
import { ROUTES } from "@/lib/routes";

/** 내 이름과 휴대폰 번호(본인인증이 준 것), 로그인하는 이메일(본인인증하고 바꿔요). */
export function MyInfo(): React.ReactElement {
  const t = useTranslations("myInfo");
  const contact = useQuery({ queryKey: MY_CONTACT_KEY, queryFn: fetchMyContact });
  return (
    <QueryState read={contact} failed={t("loadFailed")} empty={null}>
      {(mine) => (
        <>
          <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-3 text-sm text-ink">
            <dt className="text-muted">{t("name")}</dt>
            <dd>{mine.name ?? t("none")}</dd>
            <dt className="text-muted">{t("phone")}</dt>
            <dd>{mine.phone ?? t("none")}</dd>
            <dt className="text-muted">{t("email")}</dt>
            <dd className="break-all">{mine.email ?? t("none")}</dd>
          </dl>
          <Link href={ROUTES.loginPassword as Route} className="text-sm text-ink underline">
            {t("change")}
          </Link>
        </>
      )}
    </QueryState>
  );
}

/** 모든 기기에서 로그아웃: 다른 곳에 켜 둔 공짱도 함께 끝나요. */
export function SignOutEverywhere(): React.ReactElement {
  const t = useTranslations("myInfo.everywhere");
  const ending = useMutation({
    mutationFn: signOutEverywhere,
    onSuccess: (signedOutAt) => window.location.assign(signedOutAt),
  });
  return (
    <div className="flex flex-col items-start gap-2">
      <Button
        type="button"
        variant="ghost"
        size="sm"
        disabled={ending.isPending || ending.isSuccess}
        onClick={() => ending.mutate()}
      >
        {t("submit")}
      </Button>
      {ending.isError && (
        <p role="alert" className="text-sm text-error">
          {t("error")}
        </p>
      )}
    </div>
  );
}

/** 탈퇴: 한 번 더 묻고, 접수되면 어디서나 로그아웃돼요. */
export function Leave(): React.ReactElement {
  const t = useTranslations("myInfo.leave");
  const [confirming, setConfirming] = useState(false);
  const leaving = useMutation({
    mutationFn: leave,
    onSuccess: (signedOutAt) => window.location.assign(signedOutAt),
  });
  return (
    <Dialog open={confirming} onOpenChange={setConfirming}>
      <Button
        type="button"
        variant="ghost"
        size="sm"
        className="self-start"
        onClick={() => setConfirming(true)}
      >
        {t("open")}
      </Button>
      <DialogContent closeLabel={t("cancel")}>
        <DialogTitle className="text-lg font-semibold">{t("title")}</DialogTitle>
        <DialogDescription className="text-sm text-muted">{t("description")}</DialogDescription>
        {leaving.isError && (
          <p role="alert" className="text-sm text-error">
            {t("error")}
          </p>
        )}
        <div className="flex justify-end gap-2">
          <DialogClose asChild>
            <Button type="button" variant="ghost" size="sm">
              {t("cancel")}
            </Button>
          </DialogClose>
          <Button
            type="button"
            variant="destructive"
            size="sm"
            disabled={leaving.isPending || leaving.isSuccess}
            onClick={() => leaving.mutate()}
          >
            {t("submit")}
          </Button>
        </div>
      </DialogContent>
    </Dialog>
  );
}
