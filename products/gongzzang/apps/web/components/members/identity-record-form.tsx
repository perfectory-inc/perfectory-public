"use client";

import { Button } from "@gongzzang/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";
import { useRefusal } from "@/components/members/refused";
import { identityRefusal, identityToken, verifyIdentity } from "@/lib/members/identity";
import { comeBack, recordIdentity } from "@/lib/members/membership";
import { API, ROUTES } from "@/lib/routes";

/**
 * 본인인증이 없는 회원(옛 공짱에서 CI 없이 가져온 회원)의 한 번뿐인 본인인증. 다른 회원이 그 본인인증을 가졌으면 이
 * 로그인 수단이 그 회원에 붙었다고 알리고 다시 로그인하게 해요. 신청이 이름 때문에 거절된 자리에서는 `onVerified` 를
 * 받아 다시 하고, 화면을 옮기지 않아요. 탈퇴한 회원은 같은 본인인증으로 돌아와요(`returning`).
 */
export function IdentityRecordForm({
  onVerified,
  returning = false,
}: {
  readonly onVerified?: () => void;
  readonly returning?: boolean;
}): React.ReactElement {
  const t = useTranslations("identity.record");
  const tIdentity = useTranslations("identity");
  const router = useRouter();
  const refusal = useRefusal();
  const [failure, setFailure] = useState<string | null>(null);

  const record = useMutation({
    mutationFn: async (verification: Promise<string | null>) => {
      const token = await identityToken(verification);
      return returning ? comeBack(token) : recordIdentity(token);
    },
    onMutate: () => setFailure(null),
    onError: (error) => {
      const stopped = identityRefusal(error);
      setFailure(stopped ? tIdentity(stopped) : refusal(error, t("error")));
    },
    onSuccess: (result) => {
      if (result.kind !== "joined") return;
      if (onVerified) {
        onVerified();
      } else {
        router.replace(ROUTES.listings.index as Route);
        router.refresh();
      }
    },
  });

  function submit(event: FormEvent<HTMLFormElement>): void {
    event.preventDefault();
    // The verification window opens in the click itself, or the browser blocks it.
    record.mutate(verifyIdentity());
  }

  const result = record.data;
  if (result?.kind === "linked") {
    // This sign-in's logins now belong to the member who holds the verification; signing in again picks them up.
    return (
      <form action={API.auth.logout} method="POST" className="flex flex-col gap-3">
        <p role="status" className="text-sm text-ink">
          {t("linked")}
        </p>
        <Button type="submit">{t("signInAgain")}</Button>
      </form>
    );
  }
  return (
    <form onSubmit={submit} className="flex flex-col gap-4" noValidate>
      {(result?.kind === "refused" || record.isError) && (
        <p role="alert" className="text-sm text-error">
          {(result?.kind === "refused" && result.message) || failure || t("error")}
        </p>
      )}
      <Button type="submit" disabled={record.isPending}>
        {t(returning ? "comeBack" : onVerified ? "again" : "submit")}
      </Button>
    </form>
  );
}
