/** @jsxImportSource @perfectory/ui */
"use client";

import { type Claim, claimOrganization, type NewClaim } from "@perfectory/platform/member";
import { toast } from "@perfectory/ui";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useEffect, useState } from "react";
import { type BusinessValues, businessChanged, valuesOf } from "@/lib/data/business";
import businessWords from "@/lib/i18n/messages/business.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { ROUTES } from "@/lib/routes";
import { Slot } from "@/parts/board";
import { MapBoard } from "../frame/map-board";
import { useBusiness } from "../me/use-business";
import { WaitingPanel } from "../me/waiting-panel";
import { Answer } from "./answer";
import { CertificateStep, useCertificate } from "./certificate-step";
import { OfficeStep } from "./office-step";
import { type AgentFiles, NO_FILES, PersonStep } from "./person-step";
import { ValuesStep } from "./values-step";
import { type Kind, WhichStep } from "./which-step";

const useTranslations = translationsFrom(businessWords);

/** 지금 묻는 것. `answer` 는 낸 것의 답이에요. */
export type Step = "which" | "certificate" | "values" | "person" | "office" | "answer";

/** 사업자 인증(`/me/business`). 이미 소속이 있으면 그 소속을 보여요. `more` 면 다른 사업자도 인증해요. */
export function Verify({ more }: { readonly more: boolean }): React.ReactElement {
  const t = useTranslations("business");
  const router = useRouter();
  const business = useBusiness();
  const { loading, failed, memberships, claims } = business;
  const first = memberships[0]?.organization.organization_id;
  const settled = !more && first !== undefined && claims.length === 0;
  useEffect(() => {
    if (settled && first) router.replace(ROUTES.me.organization(first) as Route);
  }, [settled, first, router]);
  return (
    <MapBoard>
      <Slot>
        {loading || failed || settled ? (
          <WaitingPanel title={t("title")} read={{ ...business, loading: loading || settled }} />
        ) : (
          <Steps business={business} />
        )}
      </Slot>
    </MapBoard>
  );
}

/** 하던 인증이 있으면 그 답부터, 없으면 처음부터 물어요. */
function Steps({
  business: { memberships, claims, every },
}: {
  readonly business: ReturnType<typeof useBusiness>;
}): React.ReactElement {
  const t = useTranslations("business");
  const router = useRouter();
  const queryClient = useQueryClient();
  // 한 사람은 사업자와 중개사무소에 함께 있을 수 없어요. 사업자는 여럿이어도 돼요.
  const another = memberships.length > 0;
  const [step, setStep] = useState<Step>(
    claims.length > 0 ? "answer" : another ? "certificate" : "which",
  );
  const [kind, setKind] = useState<Kind>();
  const [values, setValues] = useState<BusinessValues>(() => valuesOf(null));
  const [delegated, setDelegated] = useState<boolean>();
  const [files, setFiles] = useState<AgentFiles>(NO_FILES);
  const certificate = useCertificate();
  /** 칸을 채운 등록증의 번호. */
  const [taken, setTaken] = useState<string | null>(null);
  const [watching, setWatching] = useState(claims[0]);
  /** 이 화면에서 적은 값으로 낸 답인가. 전에 낸 것이면 무엇을 적었는지 몰라요. */
  const [fresh, setFresh] = useState(false);

  const enter = (made: Claim) => {
    toast(t("joined"));
    router.push(
      (made.organization_id
        ? ROUTES.me.organization(made.organization_id)
        : ROUTES.me.index) as Route,
    );
  };
  const claim = useMutation({
    mutationFn: async (made: () => Promise<NewClaim>) => {
      const body = await made();
      // 국세청이 답하지 않아 받아 둔 인증을 보던 중이면 그것을 고친 것이에요: 번호를 바꿨어도 앞의 것은 거둬요.
      const before = now?.tax_office_silent && body.kind === "business" && now.claim_id;
      return (await claimOrganization({ body: before ? { ...body, instead_of: before } : body }))
        .data;
    },
    onSuccess: async (made) => {
      setFresh(true);
      setWatching(made);
      if (made.state !== "joined") setStep("answer");
      if (made.state !== "refused") certificate.forget();
      await businessChanged(queryClient);
      if (made.state === "joined") enter(made);
    },
  });

  const now = every.find(({ claim_id }) => claim_id === watching?.claim_id) ?? watching;
  const joined = step === "answer" && now?.state === "joined";
  // biome-ignore lint/correctness/useExhaustiveDependencies: 확인이 끝난 그때 한 번만 가요.
  useEffect(() => {
    if (joined && now) enter(now);
  }, [joined]);

  const go = (to: Step) => {
    claim.reset();
    setStep(to);
  };
  const reading = certificate.reading;
  const facts = { values, setValues, certificate };

  if (step === "answer" && now) {
    return (
      <Answer
        {...facts}
        claim={now}
        fresh={fresh}
        again={claim}
        delegated={delegated ?? false}
        files={files}
        office={memberships[0]?.organization.organization_id}
        onGo={go}
      />
    );
  }
  switch (step) {
    case "certificate":
      return (
        <CertificateStep
          certificate={certificate}
          taken={taken}
          onRead={(read) => {
            setTaken(certificate.id);
            setValues(valuesOf(read));
            go("values");
          }}
          onByHand={() => go("values")}
          {...(!another && { onBack: () => go("which") })}
        />
      );
    case "values":
      return (
        <ValuesStep
          // 다른 등록증을 읽었으면 열어 둔 칸도 새로 정해요.
          key={reading ? certificate.id : "by-hand"}
          {...facts}
          onBack={() => go("certificate")}
          onNext={() => go("person")}
        />
      );
    case "person":
      return (
        <PersonStep
          {...facts}
          delegated={delegated}
          onDelegated={setDelegated}
          files={files}
          onFiles={setFiles}
          claim={claim}
          onBack={() => go("values")}
        />
      );
    case "office":
      return <OfficeStep claim={claim} onBack={() => go(another ? "answer" : "which")} />;
    default:
      return (
        <WhichStep
          kind={kind}
          onChange={setKind}
          onNext={() => go(kind === "brokerage" ? "office" : "certificate")}
        />
      );
  }
}
