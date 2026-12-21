"use client";

import { Button } from "@gongzzang/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import Link from "next/link";
import { useTranslations } from "next-intl";
import { useState } from "react";

import {
  BROKERAGES_QUERY_KEY,
  claimRefusal,
  fetchInvitedBrokerage,
  joinBrokerage,
} from "@/lib/members/brokerages";
import { identityRefusal, identityToken, verifyIdentity } from "@/lib/members/identity";
import { ROUTES } from "@/lib/routes";

/** 초대 코드가 부르는 사무소를 보여 주고, 확인하면 본인인증을 한 번 거쳐 합류해요. */
export function BrokerageJoin({ code }: { readonly code: string }): React.ReactElement {
  const t = useTranslations("brokerage");
  const tIdentity = useTranslations("identity");
  const queryClient = useQueryClient();
  const invited = useQuery({
    queryKey: [...BROKERAGES_QUERY_KEY, "invited", code],
    queryFn: () => fetchInvitedBrokerage(code),
    // A miss counts against the member's day: asked once.
    retry: false,
  });
  const [refusal, setRefusal] = useState<string | null>(null);
  const join = useMutation({
    mutationFn: async (verification: Promise<string | null>) =>
      joinBrokerage(code, await identityToken(verification)),
    onMutate: () => setRefusal(null),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: BROKERAGES_QUERY_KEY }),
    onError: async (error) => {
      const stopped = identityRefusal(error);
      setRefusal(stopped ? tIdentity(stopped) : ((await claimRefusal(error)) ?? t("join.error")));
    },
  });

  if (invited.isLoading) {
    return <p className="text-sm text-[var(--color-muted)]">{t("loading")}</p>;
  }
  if (!invited.data) {
    return (
      <p role="alert" className="text-sm text-[var(--color-error)]">
        {t("join.unknown")}
      </p>
    );
  }
  if (join.data) {
    return (
      <p role="status" className="text-sm text-[var(--color-ink)]">
        {t("join.done", { role: t(`role.${join.data.role}`) })}{" "}
        <Link href={ROUTES.me.brokerage as Route} className="underline">
          {t("join.mine")}
        </Link>
      </p>
    );
  }
  return (
    <div className="flex flex-col gap-4">
      <p className="text-[var(--color-ink)]">
        {t("join.office", { office: invited.data.office_name ?? t("join.noName") })}
      </p>
      <p className="text-sm text-[var(--color-muted)]">{t("join.identity")}</p>
      {refusal && (
        <p role="alert" className="text-sm text-[var(--color-error)]">
          {refusal}
        </p>
      )}
      <Button
        type="button"
        disabled={join.isPending}
        // The verification window opens in the click itself, or the browser blocks it.
        onClick={() => join.mutate(verifyIdentity())}
      >
        {t("join.submit")}
      </Button>
    </div>
  );
}
