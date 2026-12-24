"use client";

import { Button, Field, Input, QueryState } from "@gongzzang/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import Link from "next/link";
import { useTranslations } from "next-intl";
import { useState } from "react";

import { ClaimRefused } from "@/components/members/claim-refused";
import { useRefusal } from "@/components/members/refused";
import { needsIdentity } from "@/lib/members/identity";
import { fetchInvitedTo, joinByInvite, ORGANIZATIONS_QUERY_KEY } from "@/lib/members/organizations";
import { ROUTES } from "@/lib/routes";

/** 초대 코드가 부르는 사무소를 보여 주고, 본인인증한 이름을 적으면 합류해요. */
export function InviteJoin({ code }: { readonly code: string }): React.ReactElement {
  const t = useTranslations("organization.join");
  const tRole = useTranslations("organization.memberships.role.brokerage");
  const refusal = useRefusal();
  const queryClient = useQueryClient();
  const invited = useQuery({
    queryKey: [...ORGANIZATIONS_QUERY_KEY, "invited", code],
    queryFn: () => fetchInvitedTo(code),
    // A miss counts against the member's day: asked once.
    retry: false,
  });
  const [name, setName] = useState("");
  const join = useMutation({
    mutationFn: () => joinByInvite(code, name),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ORGANIZATIONS_QUERY_KEY }),
  });

  if (join.data) {
    return (
      <p role="status" className="text-sm text-ink">
        {t("done", { role: tRole(join.data.role) })}{" "}
        <Link href={ROUTES.me.brokerage as Route} className="underline">
          {t("mine")}
        </Link>
      </p>
    );
  }
  return (
    <QueryState read={invited} failed={t("loadFailed")} empty={t("unknown")}>
      {(office) => (
        <div className="flex flex-col gap-4">
          <p className="text-ink">{t("office", { office: office.name ?? t("noName") })}</p>
          <p className="text-sm text-muted">{t("identity")}</p>
          <form
            className="flex flex-col gap-4"
            noValidate
            onSubmit={(event) => {
              event.preventDefault();
              join.mutate();
            }}
          >
            <Field id="join-name" label={t("name")}>
              {(control) => (
                <Input
                  {...control}
                  required
                  maxLength={50}
                  autoComplete="name"
                  value={name}
                  onChange={(event) => setName(event.target.value)}
                />
              )}
            </Field>
            <Button type="submit" disabled={join.isPending || name.trim() === ""}>
              {t("submit")}
            </Button>
          </form>
          {join.isError && (
            <ClaimRefused
              words={refusal(join.error, t("error"))}
              verifyAgain={needsIdentity(join.error)}
            />
          )}
        </div>
      )}
    </QueryState>
  );
}
