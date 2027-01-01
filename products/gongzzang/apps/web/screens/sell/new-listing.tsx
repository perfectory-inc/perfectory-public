/** @jsxImportSource @perfectory/ui */
"use client";

import type { Membership, Organization } from "@perfectory/platform/member";
import { myActionConsentTermsOptions } from "@perfectory/platform/member/query";
import { Alert, Button, Checkbox, Skeleton, toast } from "@perfectory/ui";
import { isWaiting, Read, useRead, useReads } from "@perfectory/ui/read";
import { useQueryClient } from "@tanstack/react-query";
import type { Route } from "next";
import dynamic from "next/dynamic";
import { useRouter, useSearchParams } from "next/navigation";
import { useTranslations } from "next-intl";
import { useState } from "react";
import { notDone, refusalDetail } from "@/lib/api/not-done";
import { useAside } from "@/lib/aside";
import { answerTerms, chosenOf } from "@/lib/data/membership";
import {
  BLANK,
  firstLacking,
  isSaid,
  isSpare,
  type Step,
  stepAfter,
  stepsOf,
} from "@/lib/listings/answers";
import { type Draft, leftDraft } from "@/lib/listings/draft";
import {
  actOnListing,
  agreeToShare,
  createListing,
  type Restriction,
  rereadListings,
  restrictionQuery,
} from "@/lib/listings/mutations";
import type { Listing } from "@/lib/listings/platform";
import { type Answers, createListingBody } from "@/lib/listings/schema";
import { withMoveIn } from "@/lib/listings/terms";
import { ROUTES } from "@/lib/routes";
import { useSend } from "@/lib/send";
import { useFirmName } from "../deals/terms";
import { ComingPanel, ReadPanel } from "../frame/read-panel";
import { useMemberships } from "../me/use-business";
import { useSellOut } from "../me/way-out";
import { Asking, needsRegister } from "./asking";
import { AskingBoard, BeforeAsking } from "./asking-board";
import type { Asks } from "./check-step";
import { mayShare } from "./in-charge";
import { NotSaved } from "./not-saved";
import { Resume } from "./resume";
import { useUploads } from "./uploads";
import { useWriting, type Writing } from "./writing";

/** 물음 옆과 적던 것을 이어 쓸 때만 보여요. */
const Answered = dynamic(() => import("./answered").then((loaded) => loaded.Answered), {
  loading: () => <Skeleton size="block" />,
});
const CheckStep = dynamic(() => import("./check-step").then((loaded) => loaded.CheckStep), {
  loading: () => <Skeleton size="block" />,
});

const Opening = () => <ComingPanel title={useTranslations("sell")("title")} way={useSellOut()} />;

// 올릴 수 있는 사람에게는 쓰이지 않아요.
const CannotYet = dynamic(() => import("./cannot-yet").then((loaded) => loaded.CannotYet), {
  loading: Opening,
});

/** 새 매물의 적던 답이 남는 이름. 같은 컴퓨터를 쓰는 다른 회원에게는 보이지 않아요. */
export const newDraft = (memberId: string) => `gongzzang:listing:new:${memberId}`;

/** 적던 매물이 어느 것인지 알아보는 답. */
const TELLING: ReadonlySet<Step> = new Set(["kind", "address", "price", "photo"]);

/** 매물 올리기(`/listings/new`). 소속이 곧 올릴 자격이라 먼저 소속을 읽어요. */
export function NewListing(): React.ReactElement {
  const t = useTranslations("sell");
  return (
    <ReadPanel title={t("title")} way={useSellOut()} read={useListers()} board={BeforeAsking}>
      {({ memberships, listers, held }) => {
        const [member] = memberships;
        const [first] = listers;
        return first && member ? (
          <Begin
            name={newDraft(member.member_id)}
            memberships={memberships}
            listers={listers}
            first={first}
          />
        ) : (
          <BeforeAsking>
            <CannotYet memberships={memberships} held={held} />
          </BeforeAsking>
        );
      }}
    </ReadPanel>
  );
}

const none = () => null;

/** 내 소속과, 지금 매물을 올릴 수 있는 곳들. 신고로 모두 막혔으면 `held` 가 가장 먼저 풀리는 것이에요. */
function useListers() {
  const mine = useMemberships();
  const open = mine
    .match<readonly Membership[]>({ waiting: () => [], lost: () => [], read: (all) => all })
    .map(({ organization }) => organization)
    .filter(({ standing }) => standing === "open");
  const reads = useReads(open.map(({ organization_id }) => restrictionQuery(organization_id)));
  return mine.flatMap((memberships) => {
    if (reads.some(isWaiting)) return Read.waiting;
    // 못 읽었으면 그대로 물어요: 막혀 있으면 올릴 때 서버가 거절해요.
    const holds = reads.map((read) =>
      read.match<Restriction | null>({ waiting: none, lost: none, read: (held) => held }),
    );
    const listers = open.filter((_, at) => !holds[at]);
    const [held] = holds
      .flatMap((one) => one ?? [])
      .sort((one, other) => one.until.localeCompare(other.until));
    return Read.of({ memberships, listers, held });
  });
}

/**
 * 적은 답을 `lister` 의 매물로 만들어요. 사무소의 것은 바로 올리고(`share` 면 공동중개도 켜요), 직거래는 회원이 고른
 * 약관(`agreed`)을 남긴 뒤 소유 확인으로 가요.
 */
function useCreate(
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
        await agreeToShare(listing.listing_id, true).catch((error) =>
          toast(notDone(error, t("open.coFailed")), { done: false }),
        );
      }
      toast(t("done.publish"));
      return lead ? ROUTES.me.leadProposal(lead) : ROUTES.me.listings;
    } catch (error) {
      toast(refusalDetail(error, t("notSaved.publish")), { done: false });
      return ROUTES.me.listing(listing.listing_id);
    }
  };
  return useSend({
    shows: "after",
    leaves: true,
    tells: "apart",
    send: async () => {
      if (!isSaid(answers)) throw new Error("unsaid");
      const { organization_id } = lister;
      const what = JSON.stringify([organization_id, createListingBody(answers)]);
      const key = draft.sent?.what === what ? draft.sent.key : crypto.randomUUID();
      writing.remember({ what, key });
      return (await createListing(answers, organization_id, key)).listing;
    },
    done: async (listing) => {
      writing.forget();
      await answerTerms(agreed.map((terms_id) => ({ terms_id, given: true }))).catch((error) =>
        toast(notDone(error, t("check.agreeFailed")), { done: false }),
      );
      const to =
        lister.kind === "business"
          ? ROUTES.me.listingPapers(listing.listing_id)
          : await publish(listing);
      void rereadListings(queryClient);
      router.push(to as Route);
    },
  });
}

/** 직거래 매물을 올릴 때(`asked`) 묻는 선택 약관과, 회원이 고른 판의 번호. */
function useAgreed(asked: boolean): { readonly asks: Asks; readonly agreed: readonly string[] } {
  const terms = useAside(
    useRead(asked ? myActionConsentTermsOptions({ path: { action: "direct_listing" } }) : null),
    "terms",
  );
  const [on, onChange] = useState<ReadonlySet<string>>(new Set());
  return {
    asks: { terms, on, onChange },
    agreed: asked && terms ? chosenOf({ ...terms, required: [] }, on) : [],
  };
}

/** 큰 단추의 말. 비워 둬도 되는 물음은 건너뛰어요. */
function wordOf(last: boolean, lacks: boolean, fixing: boolean, spare: boolean) {
  if (last && !lacks) return "submit";
  if (fixing) return "fixed";
  return spare ? "skip" : "next";
}

interface Lists {
  readonly name: string;
  readonly memberships: readonly Membership[];
  readonly listers: readonly Organization[];
  readonly first: Organization;
}

/** 중개사무소의 매물이면 사무소가 꼭 말할 것이 있어요. */
const advertisesOf = ({ kind }: Organization): Answers["advertises"] =>
  kind === "brokerage" ? "office" : null;

/** 올리는 이름을 바꾼 답. 사무소가 꼭 말할 것 가운데 아는 것은 채워 둬요. */
const listedBy =
  (lister: Organization | undefined) =>
  (now: Answers): Answers => {
    const advertises = lister ? advertisesOf(lister) : now.advertises;
    return { ...now, advertises, terms: advertises ? withMoveIn(now.terms) : now.terms };
  };

/** 고른 이름. 새로 고친 뒤에는 적던 답이 말하는 쪽의 이름이에요. */
const listerOf = ({ listers, first }: Lists, chosen: string | undefined, answers: Answers) =>
  listers.find((each) => each.organization_id === chosen) ??
  listers.find((each) => advertisesOf(each) === answers.advertises) ??
  first;

const firstOf = (lister: Organization): Draft => ({
  answers: { ...BLANK, advertises: advertisesOf(lister) },
  step: "kind",
  fixing: false,
});

function Begin(lists: Lists) {
  const { name, first } = lists;
  const t = useTranslations("sell");
  return (
    <Resume
      name={name}
      find={() => leftDraft(name)}
      title={t("title")}
      way={useSellOut()}
      words={{
        title: t("left.title"),
        what: t("left.what"),
        go: t("left.go"),
        new: t("left.new"),
      }}
      said={(left) => (
        <>
          <Answered answers={left.answers} only={(step) => TELLING.has(step)} />
          {!!left.uploading && <Alert>{t("photo.lost")}</Alert>}
        </>
      )}
    >
      {(left) => <Steps {...lists} start={left ?? firstOf(first)} />}
    </Resume>
  );
}

function Steps({ start, ...lists }: Lists & { readonly start: Draft }) {
  const { name, listers } = lists;
  const t = useTranslations("sell");
  const way = useSellOut();
  const written = useWriting(name, () => start, true);
  const { draft, change, go, register } = written;
  const [chosen, setChosen] = useState<string>();
  const lister = listerOf(lists, chosen, written.answers);
  const answers = { ...written.answers, advertises: advertisesOf(lister) };
  const writing = { ...written, answers };
  const uploads = useUploads(writing);
  const { step, fixing } = draft;
  const last = step === "check";
  // 다 물은 뒤에도 빠진 것이 있는 때는 올리는 이름을 바꿨을 때예요.
  const lacking = last && firstLacking(answers);
  const { asks, agreed } = useAgreed(last && lister.kind === "business");
  const [co, setCo] = useState(false);
  const shares =
    mayShare(lists.memberships, lister.organization_id) &&
    answers.deal_type === "sale" &&
    answers.visibility !== "private";
  const send = useCreate(writing, lister, { agreed, share: shares && co });
  const steps = stepsOf(answers);
  const at = steps.indexOf(step);
  const before = fixing ? undefined : steps[at - 1];
  const move = (to: Step, back = false) => {
    send.forget();
    go(to, back);
  };
  const onLister = (id: string) => {
    setChosen(id);
    change(listedBy(listers.find((each) => each.organization_id === id)));
  };
  const next = () => {
    if (lacking) return move(lacking, true);
    if (last) return isSaid(answers) ? send.send() : undefined;
    const to = stepAfter(step, answers, fixing);
    move(to, fixing && to !== "check");
  };
  const uploading = uploads.waiting.length > 0;
  const spare = isSpare(step, answers) && !uploading;
  const waits = last
    ? [send.busy, register.loading, uploading].includes(true)
    : needsRegister(step) && register.loading;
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
              {t(`go.${wordOf(last, Boolean(lacking), fixing, spare)}`)}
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
            onLister={onLister}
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
