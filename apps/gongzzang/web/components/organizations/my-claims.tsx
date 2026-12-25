"use client";

import { Badge, Button } from "@gongzzang/ui";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import Link from "next/link";
import { useTranslations } from "next-intl";

import { ClaimRefused } from "@/components/members/claim-refused";
import { Inquiry } from "@/components/members/inquiry";
import { useRefusal } from "@/components/members/refused";
import { type AgentPaper, AgentPapers } from "@/components/organizations/agent-papers";
import { useNextStepWords } from "@/components/organizations/claim-form";
import {
  type Claim,
  ORGANIZATIONS_QUERY_KEY,
  type OrganizationKind,
  replacePapers,
} from "@/lib/members/organizations";
import { ROUTES } from "@/lib/routes";

const TONE = {
  checking: "waiting",
  waiting: "waiting",
  joined: "done",
  refused: "refused",
} as const satisfies Record<Claim["state"], string>;

/** 내 신청: 지금 어디까지 왔고 다음에 무엇을 하면 되는지. */
export function MyClaims({
  claims,
  onClaimAgain,
}: {
  readonly claims: readonly Claim[];
  readonly onClaimAgain: (kind: OrganizationKind) => void;
}): React.ReactElement | null {
  const t = useTranslations("organization.claims");
  if (claims.length === 0) return null;
  const unlisted = (claim: Claim) => claim.state === "checking" && claim.kind === "brokerage";
  return (
    <section aria-labelledby="my-claims">
      <h2 id="my-claims" className="text-lg font-semibold text-ink">
        {t("title")}
      </h2>
      <ul className="mt-3 flex flex-col gap-3">
        {claims.map((claim) => (
          <li
            key={claim.claim_id}
            className="flex flex-col gap-3 rounded-md border border-hairline p-4 text-sm"
          >
            <div className="flex items-center justify-between gap-3">
              <h3 className="font-semibold text-ink">{claim.name ?? t(`kind.${claim.kind}`)}</h3>
              <Badge variant={TONE[claim.state]}>{t(`badge.${claim.state}`)}</Badge>
            </div>
            {claim.next_step === null ? (
              <>
                <p role="status" className="text-body">
                  {t(unlisted(claim) ? "state.unlisted" : `state.${claim.state}`)}
                </p>
                {unlisted(claim) && (
                  <Button
                    type="button"
                    variant="secondary"
                    onClick={() => onClaimAgain("brokerage")}
                  >
                    {t("fixNumber")}
                  </Button>
                )}
                {claim.state === "refused" && <Inquiry />}
              </>
            ) : (
              <NextStep claim={claim} step={claim.next_step} onClaimAgain={onClaimAgain} />
            )}
            {claim.state === "joined" && (
              <Button asChild>
                <Link href={ROUTES.listings.new as Route}>{t("newListing")}</Link>
              </Button>
            )}
          </li>
        ))}
      </ul>
    </section>
  );
}

/** 다음에 할 일마다의 단추. 여기 없는 것은 그 자리에 서류 올리기가 있어요. */
const AGAIN: Partial<Record<NonNullable<Claim["next_step"]>, "same" | "brokerage">> = {
  retake_certificate: "same",
  use_its_certificate: "same",
  check_values: "same",
  show_all_representatives: "same",
  verify_again: "same",
  claim_brokerage: "brokerage",
  ask_for_invite: "same",
  wait_until_open: "same",
  leave_first: "same",
  contact_us: "same",
};

function NextStep({
  claim,
  step,
  onClaimAgain,
}: {
  readonly claim: Claim;
  readonly step: NonNullable<Claim["next_step"]>;
  readonly onClaimAgain: (kind: OrganizationKind) => void;
}): React.ReactElement {
  const t = useTranslations("organization");
  const words = useNextStepWords();
  const again = AGAIN[step];
  return (
    <>
      {claim.state === "waiting" ? (
        // Staff look at the photo as it is; a clearer one only makes it quicker.
        <p role="status" className="text-body">
          {t("claims.state.unclear")}
        </p>
      ) : (
        <ClaimRefused words={words(claim, step)} verifyAgain={step === "verify_again"} />
      )}
      {step === "replace_power_of_attorney" && (
        <ReplacePaper claim={claim} kind="power_of_attorney" />
      )}
      {step === "replace_seal_certificate" && (
        <ReplacePaper claim={claim} kind="seal_certificate" />
      )}
      {again && (
        <Button
          type="button"
          variant="secondary"
          onClick={() => onClaimAgain(again === "same" ? claim.kind : again)}
        >
          {t(again === "same" ? "claims.again" : "claims.asBrokerage")}
        </Button>
      )}
    </>
  );
}

/** 맞지 않았던 서류 하나만 다시: 올리면 바로 직원에게 돌아가요. */
function ReplacePaper({
  claim,
  kind,
}: {
  readonly claim: Claim;
  readonly kind: AgentPaper;
}): React.ReactElement {
  const t = useTranslations("organization");
  const refusal = useRefusal();
  const queryClient = useQueryClient();
  const replace = useMutation({
    mutationFn: (documentId: string) =>
      replacePapers(claim.claim_id, { [`${kind}_id`]: documentId }),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ORGANIZATIONS_QUERY_KEY }),
  });
  return (
    <>
      <AgentPapers
        papers={[
          {
            kind,
            label: t(
              kind === "power_of_attorney"
                ? "business.powerOfAttorney"
                : "business.sealCertificate",
            ),
          },
        ]}
        uploaded={() => replace.isSuccess}
        onUploaded={(_, documentId) => replace.mutate(documentId)}
      />
      {replace.isError && (
        <p role="alert" className="text-error">
          {refusal(replace.error, t("claimError"))}
        </p>
      )}
    </>
  );
}
