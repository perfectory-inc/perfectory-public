/** @jsxImportSource @perfectory/ui */
"use client";

import { type Claim, withdrawClaim } from "@perfectory/platform/member";
import {
  Button,
  List,
  ListRow,
  Panel,
  PanelSection,
  type PanelSectionProps,
  Stack,
} from "@perfectory/ui";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useNow } from "next-intl";
import { Children, type ReactNode, useState } from "react";
import { refusalOf } from "@/lib/api/refusal";
import { type BusinessValues, businessChanged, formatBusinessNo } from "@/lib/data/business";
import businessWords from "@/lib/i18n/messages/business.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { wordOf } from "@/lib/i18n/word-of";
import { useInquiryAddress } from "@/lib/inquiry";
import { ROUTES } from "@/lib/routes";
import { Failure } from "../gate/pieces";
import { useIdentityAgain } from "../me/identity-again";
import { useWayOut } from "../me/way-out";
import type { Certificate } from "./certificate-step";
import { Differs } from "./differs";
import { type AgentFiles, businessClaim, type ClaimCall } from "./person-step";
import { ReplacePaper } from "./replace-paper";

const useTranslations = translationsFrom(businessWords);

type Asset = Extract<PanelSectionProps, { look: "question" }>["asset"];
type Refused = Exclude<
  NonNullable<Claim["next_step"]>,
  "replace_power_of_attorney" | "replace_seal_certificate"
>;

/** 받지 않은 인증마다 다음에 할 일 하나. 여기 없는 둘은 그 자리에서 서류를 다시 올려요. */
const NEXT: Record<Refused, { icon: NonNullable<Asset>["icon"]; grey?: true; to: keyof Ways }> = {
  retake_certificate: { icon: "document", to: "certificate" },
  use_its_certificate: { icon: "warning", to: "certificate" },
  show_all_representatives: { icon: "person", to: "certificate" },
  check_values: { icon: "warning", to: "certificate" },
  claim_brokerage: { icon: "document", to: "office" },
  ask_for_invite: { icon: "person", grey: true, to: "close" },
  wait_until_open: { icon: "warning", to: "inquiry" },
  claim_head_office: { icon: "document", to: "certificate" },
  verify_again: { icon: "person", to: "identity" },
  leave_first: { icon: "warning", to: "organization" },
  contact_us: { icon: "chat", to: "inquiry" },
};
/** 보통 몇 분이면 끝나는 확인이 이만큼 지나도 끝나지 않으면 늦다고 말해요. */
const LATE_MS = 30 * 60_000;
interface Ways {
  readonly certificate: () => void;
  readonly office: () => void;
  readonly close: () => void;
  readonly inquiry: () => void;
  readonly identity: () => void;
  readonly organization: () => void;
}

interface AnswerProps {
  readonly values: BusinessValues;
  readonly setValues: (values: BusinessValues) => void;
  readonly certificate: Certificate;
  readonly claim: Claim;
  readonly fresh: boolean;
  readonly again: ClaimCall;
  readonly delegated: boolean;
  readonly files: AgentFiles;
  /** 지금 속한 곳. */
  readonly office: string | undefined;
  readonly onGo: (step: "certificate" | "values" | "person" | "office") => void;
}

/** 낸 인증의 답: 기다리는 중이면 무엇을 기다리는지, 받지 않았으면 다음에 할 일 하나. */
export function Answer(props: AnswerProps): React.ReactElement {
  const { claim, values, certificate, delegated, files, again, onGo } = props;
  if (claim.state !== "refused") {
    return claim.tax_office_silent ? (
      <Silent claim={claim} fresh={props.fresh} onGo={onGo} />
    ) : (
      <Waits claim={claim} onGo={onGo} />
    );
  }
  const step = claim.next_step ?? "contact_us";
  if (step === "replace_power_of_attorney" || step === "replace_seal_certificate") {
    return (
      <ReplacePaper
        key={claim.claim_id}
        claimId={claim.claim_id}
        kind={step === "replace_power_of_attorney" ? "power_of_attorney" : "seal_certificate"}
      />
    );
  }
  const send = () => again.mutate(() => businessClaim(values, certificate.id, delegated, files));
  if (step === "check_values" && props.fresh && claim.kind === "business") {
    return (
      <Differs
        key={claim.claim_id}
        values={values}
        setValues={props.setValues}
        reading={certificate.reading}
        claim={claim}
        again={again}
        onSend={send}
        onCertificate={() => onGo("certificate")}
      />
    );
  }
  // 이 화면이 모르는 할 일이면 문의로 이끌어요.
  return <Next {...props} step={step in NEXT ? step : "contact_us"} onSend={send} />;
}

/** 국세청이 답하지 않아 적은 대로 받아 둔 동안. 저절로 다시 물으니 기다리기만 하면 되고, 고치거나 그만둘 수 있어요. */
function Silent({
  claim,
  fresh,
  onGo,
}: Pick<AnswerProps, "claim" | "fresh" | "onGo">): React.ReactElement {
  const t = useTranslations("business.answer");
  const router = useRouter();
  const queryClient = useQueryClient();
  const [asking, setAsking] = useState(false);
  const close = () => router.push(ROUTES.me.index as Route);
  const withdraw = useMutation({
    mutationFn: () => withdrawClaim({ path: { claim_id: claim.claim_id } }),
    onSuccess: async () => {
      await businessChanged(queryClient);
      close();
    },
    onError: async (error) => {
      setAsking(false);
      // 그 사이 정해졌으면 그 답을 보여요.
      if (refusalOf(error).code === "already_decided") await businessChanged(queryClient);
    },
  });
  return (
    <Told
      title={t("silent.title")}
      what={t("silent.what")}
      asset={{ icon: "document" }}
      ask={
        asking
          ? {
              title: t("askWithdraw.title"),
              description: t("askWithdraw.what"),
              onClose: () => setAsking(false),
              children: (
                <Stack gap="8">
                  <Button
                    block
                    size="l"
                    color="danger"
                    loading={withdraw.isPending}
                    onPress={() => withdraw.mutate()}
                  >
                    {t("askWithdraw.yes")}
                  </Button>
                  <Button
                    block
                    size="l"
                    color="neutral"
                    variant="weak"
                    onPress={() => setAsking(false)}
                  >
                    {t("askWithdraw.stay")}
                  </Button>
                </Stack>
              ),
            }
          : undefined
      }
      note={withdraw.error ? <Failure of={withdraw.error} fallback={t("failed")} /> : undefined}
      footer={
        <Button block size="l" onPress={close}>
          {t("close")}
        </Button>
      }
    >
      {/* 적은 값은 그 화면에만 있어요. 다시 들어왔으면 등록증부터 다시. */}
      <ListRow
        icon="document"
        title={t("fixValues")}
        note={fresh ? undefined : t("fixValuesNote")}
        onPress={() => onGo(fresh ? "values" : "certificate")}
      />
      <ListRow danger icon="close" title={t("withdraw")} onPress={() => setAsking(true)} />
    </Told>
  );
}

/** 확인이 끝나기를 기다리는 동안. */
function Waits({ claim, onGo }: Pick<AnswerProps, "claim" | "onGo">): React.ReactElement {
  const t = useTranslations("business.answer");
  const router = useRouter();
  const inquiry = useInquiryAddress();
  const waited = useNow({ updateInterval: 60_000 }).getTime() - Date.parse(claim.claimed_at);
  const checking = waited > LATE_MS ? "late" : "checking";
  const by =
    claim.state === "waiting" ? "waiting" : claim.kind === "brokerage" ? "unlisted" : checking;
  const checked = claim.being_checked;
  return (
    <Told
      title={(checked && wordOf(t, `waiting.${checked}`)) || t(`${by}.title`)}
      what={t(`${by}.what`)}
      asset={{ icon: by === "waiting" ? "document" : "check" }}
      footer={
        <Button block size="l" onPress={() => router.push(ROUTES.me.index as Route)}>
          {t("close")}
        </Button>
      }
    >
      {by === "unlisted" && (
        <ListRow icon="document" title={t("fixNumber")} onPress={() => onGo("office")} />
      )}
      {claim.next_step === "retake_certificate" && (
        <ListRow
          icon="camera"
          title={t("clearer")}
          note={t("clearerNote")}
          onPress={() => onGo("certificate")}
        />
      )}
      {by === "late" && inquiry && (
        <ListRow icon="chat" title={t("inquiry")} note={inquiry} href={`mailto:${inquiry}`} />
      )}
    </Told>
  );
}

/** 받지 않은 인증: 다음에 할 일 하나를 큰 단추로, 잘못 적었을 때의 길을 그 아래에. */
function Next({
  claim,
  values,
  step,
  fresh,
  again,
  office,
  onGo,
  onSend,
}: AnswerProps & {
  readonly step: Refused;
  readonly onSend: () => void;
}): React.ReactElement {
  const t = useTranslations("business.answer");
  const router = useRouter();
  const inquiry = useInquiryAddress();
  const brokerage = claim.kind === "brokerage";
  // 이름을 새로 확인했으니, 방금 적은 값이 있으면 그대로 다시 내요.
  const identity = useIdentityAgain(() =>
    fresh && !brokerage ? onSend() : onGo(brokerage ? "office" : "certificate"),
  );
  const ways: Ways = {
    certificate: () => onGo("certificate"),
    office: () => onGo("office"),
    close: () => router.push(ROUTES.me.index as Route),
    inquiry: () => window.location.assign(`mailto:${inquiry}`),
    identity: identity.verify,
    organization: () =>
      router.push((office ? ROUTES.me.organization(office) : ROUTES.me.index) as Route),
  };
  const failed = identity.error ?? again.error;
  const { icon, grey, to } = NEXT[step];
  // 전에 낸 인증은 번호를 알지 못해요: 방금 적은 것만 있어요.
  const number = fresh && formatBusinessNo(values.registration_number.replace(/\D/g, ""));
  const what =
    step === "claim_head_office"
      ? t("claim_head_office.what", { number: number || "none" })
      : t(`${step}.what`);
  const way = wayOf(to, brokerage, Boolean(inquiry));
  return (
    <Told
      title={t(`${step}.title`)}
      what={what}
      asset={{ icon, color: grey ? "grey" : "red" }}
      ask={identity.ask}
      note={failed ? <Failure of={failed} fallback={t("failed")} /> : undefined}
      footer={
        <Button block size="l" loading={identity.busy || again.isPending} onPress={ways[way]}>
          {t(`to.${way === "office" && brokerage ? "number" : way}`)}
        </Button>
      }
    >
      {step === "ask_for_invite" && (
        <ListRow icon="document" title={t("fixNumber")} onPress={() => onGo("office")} />
      )}
      {step === "use_its_certificate" && (
        <ListRow
          icon="document"
          title={t("fixNumber")}
          onPress={() => onGo(fresh ? "values" : "certificate")}
        />
      )}
      {step === "verify_again" && !brokerage && (
        <ListRow
          icon="person"
          title={t("asAgent")}
          note={t("asAgentNote")}
          onPress={() => onGo(fresh ? "person" : "certificate")}
        />
      )}
      {way !== "inquiry" && inquiry && (
        <ListRow icon="chat" title={t("inquiry")} note={inquiry} href={`mailto:${inquiry}`} />
      )}
    </Told>
  );
}

/** 사무소에는 등록증이 없으니 번호부터 다시, 문의할 주소가 아직 없으면 닫기. */
function wayOf(to: keyof Ways, brokerage: boolean, canAsk: boolean): keyof Ways {
  if (to === "certificate" && brokerage) return "office";
  if (to === "inquiry" && !canAsk) return "close";
  return to;
}

/** 답 한 장: 무슨 일인지와 할 일 하나, 그 아래에 둘째 길. */
function Told({
  title,
  what,
  asset,
  ask,
  note,
  footer,
  children,
}: {
  readonly title: string;
  readonly what: string;
  readonly asset: NonNullable<Asset>;
  readonly ask?: React.ComponentProps<typeof Panel>["ask"];
  readonly note?: ReactNode;
  readonly footer: ReactNode;
  readonly children?: ReactNode;
}): React.ReactElement {
  const t = useTranslations("business");
  const wayOut = useWayOut();
  return (
    <Panel title={t("title")} {...wayOut} ask={ask} note={note} footer={footer}>
      <PanelSection look="question" title={title} description={what} asset={asset}>
        {Children.toArray(children).length > 0 && <List>{children}</List>}
      </PanelSection>
    </Panel>
  );
}
