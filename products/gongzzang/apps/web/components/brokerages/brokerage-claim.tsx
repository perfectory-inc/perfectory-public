"use client";

import { Button, Input, Label } from "@gongzzang/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { type FormEvent, useState } from "react";

import {
  BROKERAGES_QUERY_KEY,
  type BrokerageNumberKind,
  claimBrokerage,
  claimRefusal,
  fetchMyBrokerages,
} from "@/lib/members/brokerages";

/** 내 중개사무소 소속과, 없으면 인증 폼. 인증되면 소속 목록이 다시 읽혀 바로 중개사로 보여요. */
export function BrokerageClaim(): React.ReactElement {
  const t = useTranslations("brokerage");
  const queryClient = useQueryClient();
  const brokerages = useQuery({ queryKey: BROKERAGES_QUERY_KEY, queryFn: fetchMyBrokerages });
  const [name, setName] = useState("");
  const [kind, setKind] = useState<BrokerageNumberKind>("license");
  const [number, setNumber] = useState("");
  const [refusal, setRefusal] = useState<string | null>(null);

  const claim = useMutation({
    mutationFn: () => claimBrokerage(name, kind, number),
    onMutate: () => setRefusal(null),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: BROKERAGES_QUERY_KEY }),
    onError: async (error) => setRefusal((await claimRefusal(error)) ?? t("claim.error")),
  });

  function submit(event: FormEvent<HTMLFormElement>): void {
    event.preventDefault();
    claim.mutate();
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
              </li>
            ))}
          </ul>
        </section>
      )}

      <form onSubmit={submit} className="flex flex-col gap-4" noValidate>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="brokerage-name">{t("claim.name")}</Label>
          <Input
            id="brokerage-name"
            autoComplete="name"
            required
            value={name}
            onChange={(event) => setName(event.target.value)}
          />
        </div>
        <fieldset className="flex gap-5 text-sm">
          <legend className="sr-only">{t("claim.kind")}</legend>
          {(["license", "registration"] as const).map((value) => (
            <label key={value} className="flex items-center gap-1.5">
              <input
                type="radio"
                name="brokerage-number-kind"
                value={value}
                checked={kind === value}
                onChange={() => setKind(value)}
              />
              {t(`claim.${value}`)}
            </label>
          ))}
        </fieldset>
        <div className="flex flex-col gap-1.5">
          <Label htmlFor="brokerage-number">{t(`claim.${kind}`)}</Label>
          <Input
            id="brokerage-number"
            required
            value={number}
            onChange={(event) => setNumber(event.target.value)}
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
          disabled={claim.isPending || name.trim() === "" || number.trim() === ""}
        >
          {t("claim.submit")}
        </Button>
      </form>
    </div>
  );
}
