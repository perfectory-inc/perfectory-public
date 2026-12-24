"use client";

import { Button, Input, Label, QueryState } from "@gongzzang/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import Link from "next/link";
import { useTranslations } from "next-intl";
import { useState } from "react";

import { ClaimRefused } from "@/components/members/claim-refused";
import {
  BROKERAGES_QUERY_KEY,
  fetchInvitedBrokerage,
  joinBrokerage,
} from "@/lib/members/brokerages";
import { ROUTES } from "@/lib/routes";

/** 초대 코드가 부르는 사무소를 보여 주고, 본인인증한 이름을 적으면 합류해요. */
export function BrokerageJoin({ code }: { readonly code: string }): React.ReactElement {
  const t = useTranslations("brokerage");
  const queryClient = useQueryClient();
  const invited = useQuery({
    queryKey: [...BROKERAGES_QUERY_KEY, "invited", code],
    queryFn: () => fetchInvitedBrokerage(code),
    // A miss counts against the member's day: asked once.
    retry: false,
  });
  const [name, setName] = useState("");
  const join = useMutation({
    mutationFn: () => joinBrokerage(code, name),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: BROKERAGES_QUERY_KEY }),
  });

  if (join.data) {
    return (
      <p role="status" className="text-sm text-ink">
        {t("join.done", { role: t(`role.${join.data.role}`) })}{" "}
        <Link href={ROUTES.me.brokerage as Route} className="underline">
          {t("join.mine")}
        </Link>
      </p>
    );
  }
  return (
    <QueryState read={invited} failed={t("join.loadFailed")} empty={t("join.unknown")}>
      {(office) => (
        <div className="flex flex-col gap-4">
          <p className="text-ink">
            {t("join.office", { office: office.office_name ?? t("join.noName") })}
          </p>
          <p className="text-sm text-muted">{t("join.identity")}</p>
          <form
            className="flex flex-col gap-4"
            noValidate
            onSubmit={(event) => {
              event.preventDefault();
              join.mutate();
            }}
          >
            <div className="flex flex-col gap-1.5">
              <Label htmlFor="join-name">{t("join.name")}</Label>
              <Input
                id="join-name"
                required
                maxLength={50}
                autoComplete="name"
                value={name}
                onChange={(event) => setName(event.target.value)}
              />
            </div>
            <Button type="submit" disabled={join.isPending || name.trim() === ""}>
              {t("join.submit")}
            </Button>
          </form>
          {join.isError && <ClaimRefused error={join.error} fallback={t("join.error")} />}
        </div>
      )}
    </QueryState>
  );
}
