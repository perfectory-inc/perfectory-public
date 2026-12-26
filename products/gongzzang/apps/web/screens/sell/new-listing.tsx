/** @jsxImportSource @perfectory/ui */
"use client";

import type { Membership, Organization } from "@perfectory/platform/member";
import { myActionConsentTermsOptions } from "@perfectory/platform/member/query";
import { Alert, Button, Checkbox, Panel, PanelSection, Skeleton, toast } from "@perfectory/ui";
import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import dynamic from "next/dynamic";
import { useRouter, useSearchParams } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { refusalDetail } from "@/lib/api/refusal";
import { answerTerms, chosenOf } from "@/lib/data/membership";
import { BLANK, isSaid, isSpare, type Step, stepAfter, stepsOf } from "@/lib/listings/answers";
import { type Draft, leftDraft } from "@/lib/listings/draft";
import {
  actOnListing,
  agreeToShare,
  createListing,
  MY_LISTINGS_KEY,
  restrictionQuery,
} from "@/lib/listings/mutations";
import type { Listing } from "@/lib/listings/platform";
import { reportedAs } from "@/lib/listings/report";
import { createListingBody } from "@/lib/listings/schema";
import { ROUTES } from "@/lib/routes";
import { useFirmName } from "../deals/terms";
import { WaitingPanel } from "../frame/waiting-panel";
import { Inquiry } from "../inquiry";
import { useBusiness } from "../me/use-business";
import { useSellOut } from "../me/way-out";
import { useDay } from "../notifications/when";
import { Answered } from "./answered";
import { Asking } from "./asking";
import { AskingBoard } from "./asking-board";
import type { Asks } from "./check-step";
import { Ready, ToAgent } from "./home";
import { NotSaved } from "./not-saved";
import { useUploads } from "./uploads";
import { useWriting, type Writing } from "./writing";

const CheckStep = dynamic(() => import("./check-step").then((loaded) => loaded.CheckStep), {
  loading: () => <Skeleton size="block" />,
});

/** 새 매물의 적던 답이 남는 이름. 같은 컴퓨터를 쓰는 다른 회원에게는 보이지 않아요. */
export const newDraft = (memberId: string) => `gongzzang:listing:new:${memberId}`;

/** 적던 매물이 어느 것인지 알아보는 답. */
const TELLING: ReadonlySet<Step> = new Set(["kind", "address", "price", "photo"]);

/** 매물 올리기(`/listings/new`). 소속이 곧 올릴 자격이라 먼저 소속을 읽어요. */
export function NewListing(): React.ReactElement {
  const t = useTranslations("sell");
  const { business, listers, held } = useListers();
  const way = useSellOut();
  const { memberships } = business;
  const [first] = listers;
  const [member] = memberships;
  if (business.loading || business.failed) {
    return (
      <AskingBoard onMap={false}>
        <WaitingPanel title={t("title")} way={way} read={business} />
      </AskingBoard>
    );
  }
  if (first && member) {
    return <Begin name={newDraft(member.member_id)} listers={listers} first={first} />;
  }
  return (
    <AskingBoard onMap={false}>
      <CannotYet why={held ? "restricted" : whyOf(memberships)} held={held} />
    </AskingBoard>
  );
}

/** 이 회원이 지금 매물을 올릴 수 있는 곳들. 신고로 모두 막혔으면 `held` 가 가장 먼저 풀리는 것이에요. */
function useListers() {
  const business = useBusiness();
  const open = business.memberships
    .filter(({ role, organization }) => role !== "assistant" && organization.standing === "open")
    .map(({ organization }) => organization);
  const reads = useQueries({
    queries: open.map(({ organization_id }) => restrictionQuery(organization_id)),
  });
  // 못 읽었으면 그대로 물어요: 막혀 있으면 올릴 때 서버가 거절해요.
  const listers = open.filter((_, at) => !reads[at]?.data);
  const [held] =
    listers.length > 0
      ? []
      : reads
          .flatMap(({ data }) => data ?? [])
          .sort((one, other) => one.until.localeCompare(other.until));
  const loading = business.loading || reads.some(({ isPending }) => isPending);
  return { business: { ...business, loading }, listers, held };
}

type Why = "none" | "assistant" | "paused" | "closed" | "restricted";

function whyOf(memberships: readonly Membership[]): Why {
  if (memberships.length === 0) return "none";
  const own = memberships.filter(({ role }) => role !== "assistant");
  if (own.length === 0) return "assistant";
  return own.some(({ organization }) => organization.standing === "paused") ? "paused" : "closed";
}

/** 아직 올릴 수 없는 이유와, 그러면 할 일. */
function CannotYet({
  why,
  held,
}: {
  readonly why: Why;
  readonly held: { readonly until: string; readonly reasons: readonly string[] } | undefined;
}) {
  const t = useTranslations("sell");
  const dayText = useDay();
  const [now] = useState(Date.now);
  const router = useRouter();
  const way = useSellOut();
  const reasons = reportedAs(held?.reasons ?? []);
  return (
    <Panel title={t("title")} {...way}>
      <PanelSection
        look="question"
        title={t(`why.${why}`, { day: held ? dayText(held.until, now) : "" })}
        description={reasons ? t("why.restrictedFor", { reasons }) : t(`why.${why}What`)}
      >
        {(why === "none" || why === "closed") && (
          <Button block size="l" onPress={() => router.push(ROUTES.me.business as Route)}>
            {t("why.verify")}
          </Button>
        )}
        {why !== "none" && <Inquiry />}
        {why === "none" && (
          <>
            <ToAgent />
            <Ready />
          </>
        )}
      </PanelSection>
    </Panel>
  );
}

/**
 * 적은 답을 `lister` 의 매물로 만들어요. 사무소의 것은 바로 올리고(`share` 면 공동중개도 켜요), 직거래는 회원이 고른
 * 약관(`agreed`)을 남긴 뒤 소유 확인으로 가요.
 */
function useSend(
  writing: Writing,
  lister: Organization,
  { agreed, share }: { readonly agreed: readonly string[]; readonly share: boolean },
) {
  const t = useTranslations("sell");
  const router = useRouter();
  const queryClient = useQueryClient();
  const { draft, answers } = writing;
  const lead = useSearchParams().get("lead");
  /** 올리고, 다음에 갈 곳을 답해요. 못 올려도 매물은 저장돼 있어요. */
  const publish = async (listing: Listing): Promise<string> => {
    try {
      await actOnListing(listing, { step: "publish" });
      if (share) {
        await agreeToShare(listing.listing_id, true).catch(() =>
          toast(t("open.coFailed"), { done: false }),
        );
      }
      toast(t("done.publish"));
      return lead ? ROUTES.me.leadProposal(lead) : ROUTES.me.listings;
    } catch (error) {
      toast(refusalDetail(error, t("notSaved.publish")), { done: false });
      return ROUTES.me.listing(listing.listing_id);
    }
  };
  return useMutation({
    mutationFn: async () => {
      if (!isSaid(answers)) throw new Error("unsaid");
      const { organization_id } = lister;
      const what = JSON.stringify([organization_id, createListingBody(answers)]);
      const key = draft.sent?.what === what ? draft.sent.key : crypto.randomUUID();
      writing.remember({ what, key });
      return (await createListing(answers, organization_id, key)).listing;
    },
    onSuccess: async (listing) => {
      writing.forget();
      await answerTerms(agreed.map((terms_id) => ({ terms_id, given: true }))).catch(() =>
        toast(t("check.agreeFailed"), { done: false }),
      );
      const to =
        lister.kind === "business"
          ? ROUTES.me.listingPapers(listing.listing_id)
          : await publish(listing);
      void queryClient.invalidateQueries({ queryKey: MY_LISTINGS_KEY });
      router.push(to as Route);
    },
  });
}

/** 직거래 매물을 올릴 때(`asked`) 묻는 선택 약관과, 회원이 고른 판의 번호. */
function useAgreed(asked: boolean): { readonly asks: Asks; readonly agreed: readonly string[] } {
  const { data: terms } = useQuery({
    ...myActionConsentTermsOptions({ path: { action: "direct_listing" } }),
    enabled: asked,
  });
  const [on, onChange] = useState<ReadonlySet<string>>(new Set());
  return {
    asks: { terms, on, onChange },
    agreed: asked && terms ? chosenOf({ ...terms, required: [] }, on) : [],
  };
}

/** 큰 단추의 말. 비워 둬도 되는 물음은 건너뛰어요. */
function wordOf(last: boolean, fixing: boolean, spare: boolean) {
  if (last) return "submit";
  if (fixing) return "fixed";
  return spare ? "skip" : "next";
}

interface Lists {
  readonly name: string;
  readonly listers: readonly Organization[];
  readonly first: Organization;
}

/** 적다가 창을 닫은 매물이 있으면 이어서 올릴지 먼저 물어요. 같은 창에서는 묻지 않고 이어져요. */
function Begin(lists: Lists) {
  const { name } = lists;
  const t = useTranslations("sell");
  const way = useSellOut();
  const [left, setLeft] = useState(() => (sessionStorage.getItem(name) ? null : leftDraft(name)));
  const [start, setStart] = useState<Draft>({ answers: BLANK, step: "kind", fixing: false });
  if (!left) return <Steps {...lists} start={start} />;
  return (
    <AskingBoard onMap={false}>
      <Panel
        title={t("title")}
        {...way}
        footer={
          <>
            <Button size="l" color="neutral" variant="weak" onPress={() => setLeft(null)}>
              {t("left.new")}
            </Button>
            <Button
              block
              size="l"
              onPress={() => {
                setStart(left);
                setLeft(null);
              }}
            >
              {t("left.go")}
            </Button>
          </>
        }
      >
        <PanelSection look="question" title={t("left.title")} description={t("left.what")}>
          <Answered answers={left.answers} only={(step) => TELLING.has(step)} />
          {!!left.uploading && <Alert>{t("photo.lost")}</Alert>}
        </PanelSection>
      </Panel>
    </AskingBoard>
  );
}

function Steps({ name, listers, first, start }: Lists & { readonly start: Draft }) {
  const t = useTranslations("sell");
  const way = useSellOut();
  const writing = useWriting(name, () => start, true);
  const { draft, answers, go, register } = writing;
  const uploads = useUploads(writing);
  const [chosen, setChosen] = useState<string>();
  const lister = listers.find((each) => each.organization_id === chosen) ?? first;
  const { step, fixing } = draft;
  const last = step === "check";
  const { asks, agreed } = useAgreed(last && lister.kind === "business");
  const [co, setCo] = useState(false);
  const shares =
    lister.kind === "brokerage" && answers.deal_type === "sale" && answers.visibility !== "private";
  const send = useSend(writing, lister, { agreed, share: shares && co });
  const steps = stepsOf(answers);
  const at = steps.indexOf(step);
  const before = fixing ? undefined : steps[at - 1];
  const move = (to: Step, back = false) => {
    send.reset();
    go(to, back);
  };
  const next = () => {
    if (last) return isSaid(answers) ? send.mutate() : undefined;
    const to = stepAfter(step, answers, fixing);
    move(to, fixing && to !== "check");
  };
  const uploading = uploads.waiting.length > 0;
  const spare = isSpare(step, answers) && !uploading;
  const waits = last
    ? [send.isPending, send.isSuccess, register.loading, uploading].includes(true)
    : step === "part" && register.loading;
  return (
    <AskingBoard onMap={step === "address"} reset={String(answers.places.length)}>
      <Asking
        title={t("title")}
        {...way}
        step={step}
        writing={writing}
        uploads={uploads}
        progress={{ at: at + 1, of: steps.length }}
        note={send.error && <NotSaved of={send.error} writing={writing} />}
        onSubmit={next}
        footer={
          <>
            {before && (
              <Button size="l" color="neutral" variant="weak" onPress={() => move(before)}>
                {t("go.back")}
              </Button>
            )}
            <Button block size="l" type="submit" loading={waits}>
              {t(`go.${wordOf(last, fixing, spare)}`)}
            </Button>
          </>
        }
        // 주소를 고를 때는 오른쪽을 비워 지도에서 땅을 누를 수 있어요.
        {...(step !== "address" && {
          aside: {
            title: t(last ? "answers.all" : "answers.soFar"),
            narrow: last ? ("below" as const) : ("none" as const),
            items: [
              {
                id: "answers",
                children: <Answered answers={answers} at={step} onGo={(to) => move(to, last)} />,
              },
            ],
          },
        })}
      >
        {step === "open" && shares && <Share on={co} onChange={setCo} />}
        {last && (
          <CheckStep
            answers={answers}
            listers={listers}
            lister={lister}
            onLister={setChosen}
            asks={asks}
          />
        )}
      </Asking>
    </AskingBoard>
  );
}

/** 사무소의 매매를 올리며 우리 중개법인과 공동중개할지. */
function Share({
  on,
  onChange,
}: {
  readonly on: boolean;
  readonly onChange: (on: boolean) => void;
}) {
  const t = useTranslations("sell.open");
  const firm = useFirmName();
  return <Checkbox label={t("co", { firm })} help={t("coWhat")} checked={on} onChange={onChange} />;
}
