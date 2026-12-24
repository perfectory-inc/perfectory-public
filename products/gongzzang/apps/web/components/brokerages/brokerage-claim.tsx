"use client";

import { Button, Input, Label, NativeSelect, QueryState } from "@gongzzang/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { ClaimRefused } from "@/components/members/claim-refused";
import {
  BROKERAGES_QUERY_KEY,
  type BrokerageMembership,
  claimBrokerage,
  fetchBrokerageInvite,
  fetchMyBrokerages,
  fetchOfficeMembers,
  inviteLink,
  removeOfficeMember,
  STAFF_ROLES,
  setOfficeMemberRole,
} from "@/lib/members/brokerages";

/** 내 중개사무소 소속. 대표에게는 사무소 초대 링크·코드와 소속 인원(직위 정하기·내보내기)이 보여요. */
export function MyBrokerages(): React.ReactElement {
  const t = useTranslations("brokerage");
  const brokerages = useQuery({ queryKey: BROKERAGES_QUERY_KEY, queryFn: fetchMyBrokerages });

  return (
    <QueryState read={brokerages} failed={t("loadError")} empty={null}>
      {(memberships) =>
        memberships.length > 0 && (
          <section aria-labelledby="brokerage-verified">
            <h2 id="brokerage-verified" className="text-lg font-semibold text-ink">
              {t("verified")}
            </h2>
            <ul className="mt-3 flex flex-col gap-2">
              {memberships.map((membership) => (
                <li
                  key={membership.brokerage_id}
                  className="rounded-md border border-hairline px-4 py-3 text-sm"
                >
                  {t(`role.${membership.role}`)}
                  {membership.role === "representative" && (
                    <>
                      <OfficeInvite membership={membership} />
                      <OfficeMembers membership={membership} />
                    </>
                  )}
                </li>
              ))}
            </ul>
          </section>
        )
      }
    </QueryState>
  );
}

/** 대표 인증 폼. 인증되면 소속 목록이 다시 읽혀 바로 중개사로 보여요. */
export function BrokerageClaim(): React.ReactElement {
  const t = useTranslations("brokerage");
  const queryClient = useQueryClient();
  const [registrationNo, setRegistrationNo] = useState("");
  const [representativeName, setRepresentativeName] = useState("");

  const claim = useMutation({
    mutationFn: () => claimBrokerage(registrationNo, representativeName),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: BROKERAGES_QUERY_KEY }),
  });

  function submit(event: FormEvent<HTMLFormElement>): void {
    event.preventDefault();
    claim.mutate();
  }

  return (
    <div className="flex flex-col gap-4">
      <form onSubmit={submit} className="flex flex-col gap-4" noValidate>
        <p className="text-sm text-muted">{t("claim.identity")}</p>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="brokerage-registration">{t("claim.registration")}</Label>
          <Input
            id="brokerage-registration"
            required
            value={registrationNo}
            onChange={(event) => setRegistrationNo(event.target.value)}
          />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="brokerage-representative">{t("claim.representativeName")}</Label>
          <Input
            id="brokerage-representative"
            required
            maxLength={50}
            autoComplete="off"
            value={representativeName}
            onChange={(event) => setRepresentativeName(event.target.value)}
          />
        </div>
        {claim.data && (
          <p role="status" className="text-sm text-ink">
            {t("claim.done")}
          </p>
        )}
        <Button
          type="submit"
          disabled={
            claim.isPending || registrationNo.trim() === "" || representativeName.trim() === ""
          }
        >
          {t("claim.submit")}
        </Button>
      </form>
      {claim.isError && <ClaimRefused error={claim.error} fallback={t("claim.error")} />}
    </div>
  );
}

/** 대표가 보는 사무소 초대 링크와 코드. 복사해 건네고, 새었다 싶으면 다시 만들어요(옛 링크는 바로 끝나요). */
function OfficeInvite({
  membership,
}: {
  readonly membership: BrokerageMembership;
}): React.ReactElement {
  const t = useTranslations("brokerage");
  const queryClient = useQueryClient();
  const queryKey = [...BROKERAGES_QUERY_KEY, membership.brokerage_id, "invite"];
  const invite = useQuery({
    queryKey,
    queryFn: () => fetchBrokerageInvite(membership.brokerage_id),
  });
  const remake = useMutation({
    mutationFn: () => fetchBrokerageInvite(membership.brokerage_id, true),
    onSuccess: (made) => queryClient.setQueryData(queryKey, made),
  });
  const [copied, setCopied] = useState(false);

  return (
    <section aria-label={t("invite.title")} className="mt-3 flex flex-col gap-2">
      <h3 className="font-semibold text-ink">{t("invite.title")}</h3>
      <QueryState read={invite} failed={t("invite.loadFailed")} empty={null}>
        {({ code, expires_at }) => {
          const link = inviteLink(window.location.origin, code);
          return (
            <>
              <p className="text-muted">{t("invite.description")}</p>
              <p className="break-all font-mono">{link}</p>
              <p>
                {t("invite.code")} <span className="font-mono font-semibold">{code}</span>
                {" · "}
                {t("invite.expires", {
                  at: new Date(expires_at).toLocaleDateString("ko-KR"),
                })}
              </p>
              <span className="flex gap-2">
                <Button
                  type="button"
                  onClick={() =>
                    navigator.clipboard.writeText(link).then(
                      () => setCopied(true),
                      () => setCopied(false),
                    )
                  }
                >
                  {copied ? t("invite.copied") : t("invite.copy")}
                </Button>
                <Button
                  type="button"
                  variant="secondary"
                  disabled={remake.isPending}
                  onClick={() => {
                    setCopied(false);
                    remake.mutate();
                  }}
                >
                  {t("invite.remake")}
                </Button>
              </span>
              {remake.isError && (
                <p role="alert" className="text-error">
                  {t("invite.error")}
                </p>
              )}
            </>
          );
        }}
      </QueryState>
    </section>
  );
}

/** 대표가 보는 소속 인원. 실명 대신 가린 이메일로 알아보고, 직위를 정하거나 내보내요. */
function OfficeMembers({
  membership,
}: {
  readonly membership: BrokerageMembership;
}): React.ReactElement {
  const t = useTranslations("brokerage");
  const queryClient = useQueryClient();
  const queryKey = [...BROKERAGES_QUERY_KEY, membership.brokerage_id, "members"];
  const members = useQuery({
    queryKey,
    queryFn: () => fetchOfficeMembers(membership.brokerage_id),
    select: (all) => all.filter((member) => member.role !== "representative"),
  });
  const change = useMutation({
    mutationFn: ({
      memberId,
      role,
    }: {
      memberId: string;
      role: (typeof STAFF_ROLES)[number] | null;
    }) =>
      role
        ? setOfficeMemberRole(membership.brokerage_id, memberId, role)
        : removeOfficeMember(membership.brokerage_id, memberId),
    onSettled: () => queryClient.invalidateQueries({ queryKey }),
  });

  return (
    <section aria-label={t("members.title")} className="mt-3 flex flex-col gap-2">
      <h3 className="font-semibold text-ink">{t("members.title")}</h3>
      <QueryState read={members} failed={t("members.loadFailed")} empty={t("members.empty")}>
        {(staff) => (
          <ul className="flex flex-col gap-2">
            {staff.map((member) => (
              <li
                key={member.member_id}
                className="flex flex-wrap items-center justify-between gap-3"
              >
                <span>{member.contact_hint ?? t("members.unknown")}</span>
                <span className="flex gap-2">
                  <NativeSelect
                    aria-label={t("members.role")}
                    value={member.role}
                    disabled={change.isPending}
                    onChange={(event) =>
                      change.mutate({
                        memberId: member.member_id,
                        role: event.target.value as (typeof STAFF_ROLES)[number],
                      })
                    }
                    className="w-auto"
                  >
                    {STAFF_ROLES.map((role) => (
                      <option key={role} value={role}>
                        {t(`role.${role}`)}
                      </option>
                    ))}
                  </NativeSelect>
                  <Button
                    type="button"
                    variant="secondary"
                    disabled={change.isPending}
                    onClick={() => change.mutate({ memberId: member.member_id, role: null })}
                  >
                    {t("members.remove")}
                  </Button>
                </span>
              </li>
            ))}
          </ul>
        )}
      </QueryState>
      {change.isError && (
        <p role="alert" className="text-error">
          {t("members.error")}
        </p>
      )}
    </section>
  );
}
