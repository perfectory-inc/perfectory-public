"use client";

import { Button, Input, Label } from "@gongzzang/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import { claimRefusal } from "@/lib/members/brokerages";
import {
  BUSINESSES_QUERY_KEY,
  claimBusiness,
  fetchMyBusinesses,
  formatBusinessNo,
} from "@/lib/members/businesses";
import { identityRefusal, identityToken, verifyIdentity } from "@/lib/members/identity";

/** 내 사업자와 사업자 인증 폼. 인증되면 목록이 다시 읽혀 바로 직거래 매물을 낼 수 있어요. */
export function BusinessClaim(): React.ReactElement {
  const t = useTranslations("business");
  const tIdentity = useTranslations("identity");
  const queryClient = useQueryClient();
  const businesses = useQuery({ queryKey: BUSINESSES_QUERY_KEY, queryFn: fetchMyBusinesses });
  const [businessNo, setBusinessNo] = useState("");
  const [startDate, setStartDate] = useState("");
  const [refusal, setRefusal] = useState<string | null>(null);

  const claim = useMutation({
    mutationFn: async (verification: Promise<string | null>) =>
      claimBusiness(businessNo, startDate, await identityToken(verification)),
    onMutate: () => setRefusal(null),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: BUSINESSES_QUERY_KEY }),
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

  if (businesses.isLoading) {
    return <p className="text-sm text-[var(--color-muted)]">{t("loading")}</p>;
  }
  if (businesses.isError || !businesses.data) {
    return <p className="text-sm text-[var(--color-error)]">{t("loadError")}</p>;
  }

  return (
    <div className="flex flex-col gap-8">
      {businesses.data.length > 0 && (
        <section aria-labelledby="business-verified">
          <h3 id="business-verified" className="font-semibold text-[var(--color-ink)]">
            {t("verified")}
          </h3>
          <ul className="mt-3 flex flex-col gap-2">
            {businesses.data.map((membership) => (
              <li
                key={membership.business_id}
                className="rounded-[var(--radius-md)] border border-[var(--color-hairline)] px-4 py-3 text-sm"
              >
                {formatBusinessNo(membership.business_no)}
              </li>
            ))}
          </ul>
        </section>
      )}

      <form onSubmit={submit} className="flex flex-col gap-4" noValidate>
        <p className="text-sm text-[var(--color-muted)]">{t("claim.identity")}</p>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="business-no">{t("claim.businessNo")}</Label>
          <Input
            id="business-no"
            inputMode="numeric"
            required
            placeholder="000-00-00000"
            value={businessNo}
            onChange={(event) => setBusinessNo(event.target.value)}
          />
        </div>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="business-start">{t("claim.startDate")}</Label>
          <Input
            id="business-start"
            type="date"
            required
            value={startDate}
            onChange={(event) => setStartDate(event.target.value)}
          />
        </div>
        {refusal && (
          <p role="alert" className="text-sm text-[var(--color-error)]">
            {refusal}
          </p>
        )}
        {claim.isSuccess && (
          <p role="status" className="text-sm text-[var(--color-ink)]">
            {t("claim.done")}
          </p>
        )}
        <Button
          type="submit"
          disabled={claim.isPending || businessNo.trim() === "" || startDate === ""}
        >
          {t("claim.submit")}
        </Button>
      </form>
    </div>
  );
}
