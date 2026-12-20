"use client";

import { Button, Input, Label } from "@gongzzang/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import {
  BROKERAGES_QUERY_KEY,
  type BrokerageMembership,
  claimBrokerage,
  claimRefusal,
  decideBrokerageRequest,
  fetchBrokerageRequests,
  fetchMyBrokerages,
} from "@/lib/members/brokerages";
import { identityRefusal, identityToken, verifyIdentity } from "@/lib/members/identity";

/**
 * 내 중개사무소 소속과 인증 폼. 대표로 인증되면 소속 목록이 다시 읽혀 바로 중개사로 보이고, 그 밖의 소속은
 * 대표 승인 대기로 보여요. 대표에게는 사무소에 들어오려는 신청과 승인·거절 버튼이 보여요.
 */
export function BrokerageClaim(): React.ReactElement {
  const t = useTranslations("brokerage");
  const tIdentity = useTranslations("identity");
  const queryClient = useQueryClient();
  const brokerages = useQuery({ queryKey: BROKERAGES_QUERY_KEY, queryFn: fetchMyBrokerages });
  const [registrationNo, setRegistrationNo] = useState("");
  const [refusal, setRefusal] = useState<string | null>(null);

  const claim = useMutation({
    mutationFn: async (verification: Promise<string | null>) =>
      claimBrokerage(registrationNo, await identityToken(verification)),
    onMutate: () => setRefusal(null),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: BROKERAGES_QUERY_KEY }),
    onError: async (error) => {
      const stopped = identityRefusal(error);
      setRefusal(stopped ? tIdentity(stopped) : ((await claimRefusal(error)) ?? t("claim.error")));
    },
  });

  function submit(event: FormEvent<HTMLFormElement>): void {
    event.preventDefault();
    // The verification window opens in the click itself, or the browser blocks it.
    claim.mutate(verifyIdentity());
  }

  if (brokerages.isLoading) {
    return <p className="text-sm text-[var(--color-muted)]">{t("loading")}</p>;
  }
  if (brokerages.isError || !brokerages.data) {
    return <p className="text-sm text-[var(--color-error)]">{t("loadError")}</p>;
  }

  return (
    <div className="flex flex-col gap-8">
      {brokerages.data.length > 0 && (
        <section aria-labelledby="brokerage-verified">
          <h2 id="brokerage-verified" className="text-lg font-semibold text-[var(--color-ink)]">
            {t("verified")}
          </h2>
          <ul className="mt-3 flex flex-col gap-2">
            {brokerages.data.map((membership) => (
              <li
                key={membership.brokerage_id}
                className="rounded-[var(--radius-md)] border border-[var(--color-hairline)] px-4 py-3 text-sm"
              >
                {t(`role.${membership.role}`)}
                {membership.role === "representative" && <OfficeRequests membership={membership} />}
              </li>
            ))}
          </ul>
        </section>
      )}

      <form onSubmit={submit} className="flex flex-col gap-4" noValidate>
        <p className="text-sm text-[var(--color-muted)]">{t("claim.identity")}</p>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="brokerage-registration">{t("claim.registration")}</Label>
          <Input
            id="brokerage-registration"
            required
            value={registrationNo}
            onChange={(event) => setRegistrationNo(event.target.value)}
          />
        </div>
        {refusal && (
          <p role="alert" className="text-sm text-[var(--color-error)]">
            {refusal}
          </p>
        )}
        {claim.data && (
          <p role="status" className="text-sm text-[var(--color-ink)]">
            {claim.data.kind === "joined" ? t("claim.done") : t("claim.pending")}
          </p>
        )}
        <Button type="submit" disabled={claim.isPending || registrationNo.trim() === ""}>
          {t("claim.submit")}
        </Button>
      </form>
    </div>
  );
}

/** 대표가 보는, 사무소에 들어오려는 신청. 실명 대신 가린 이메일과 신청 시각으로 알아봐요. */
function OfficeRequests({
  membership,
}: {
  readonly membership: BrokerageMembership;
}): React.ReactElement | null {
  const t = useTranslations("brokerage");
  const queryClient = useQueryClient();
  const queryKey = [...BROKERAGES_QUERY_KEY, membership.brokerage_id, "requests"];
  const requests = useQuery({
    queryKey,
    queryFn: () => fetchBrokerageRequests(membership.brokerage_id),
  });
  const decide = useMutation({
    mutationFn: ({ memberId, approve }: { memberId: string; approve: boolean }) =>
      decideBrokerageRequest(membership.brokerage_id, memberId, approve),
    onSettled: () => queryClient.invalidateQueries({ queryKey }),
  });

  if (!requests.data || requests.data.length === 0) return null;
  return (
    <section aria-label={t("requests.title")} className="mt-3 flex flex-col gap-2">
      <h3 className="font-semibold text-[var(--color-ink)]">{t("requests.title")}</h3>
      <ul className="flex flex-col gap-2">
        {requests.data.map((request) => (
          <li key={request.member_id} className="flex items-center justify-between gap-3">
            <span>
              {t("requests.item", {
                who: request.contact_hint ?? t("requests.unknown"),
                role: t(`role.${request.role}`),
                at: new Date(request.requested_at).toLocaleString("ko-KR"),
              })}
            </span>
            <span className="flex gap-2">
              <Button
                type="button"
                disabled={decide.isPending}
                onClick={() => decide.mutate({ memberId: request.member_id, approve: true })}
              >
                {t("requests.approve")}
              </Button>
              <Button
                type="button"
                variant="secondary"
                disabled={decide.isPending}
                onClick={() => decide.mutate({ memberId: request.member_id, approve: false })}
              >
                {t("requests.refuse")}
              </Button>
            </span>
          </li>
        ))}
      </ul>
      {decide.isError && (
        <p role="alert" className="text-[var(--color-error)]">
          {t("requests.error")}
        </p>
      )}
    </section>
  );
}
