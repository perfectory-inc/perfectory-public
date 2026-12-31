/** @jsxImportSource @perfectory/ui */
"use client";

import { Alert, Button, toast, useNarrow } from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import sellWords from "@/lib/i18n/messages/sell.ko.json";
import sellManageWords from "@/lib/i18n/messages/sell-manage.ko.json";
import sellSavedWords from "@/lib/i18n/messages/sell-saved.ko.json";
import sellStepsWords from "@/lib/i18n/messages/sell-steps.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import { firstLacking, isSaid, type Step, stepAfter } from "@/lib/listings/answers";
import { editListing, type MyListing } from "@/lib/listings/mutations";
import { type Answers, answersOf } from "@/lib/listings/schema";
import { withMoveIn } from "@/lib/listings/terms";
import { ROUTES } from "@/lib/routes";
import { Asking } from "./asking";
import { lacksAdvertised } from "./missing";
import { isMoved, NotSaved } from "./not-saved";
import { isAsked } from "./standing";
import { useUploads } from "./uploads";
import { photosOf, useReread } from "./use-act";
import { useWriting } from "./writing";

const useTranslations = translationsFrom(
  sellWords,
  sellManageWords,
  sellSavedWords,
  sellStepsWords,
);

/**
 * 고칠 답. 중개 매물이 꼭 말할 것은 그것을 채우러 왔을 때와, 있던 것이 이 고침 때문에 빠질 때 물어요: 전부터 빠진 매물의
 * 값은 그대로 고칠 수 있어요. 직거래 매물은 중개를 맡기려고 채워요.
 */
function toEdit(held: MyListing, first: Step, photos: ReturnType<typeof photosOf>): Answers {
  const answers = answersOf(held.listing, photos);
  if (first === "advertised") {
    const advertises = answers.advertises ?? "owner";
    return { ...answers, advertises, terms: withMoveIn(answers.terms) };
  }
  return { ...answers, advertises: lacksAdvertised(held) ? null : answers.advertises };
}

/** 올린 매물의 물음 하나를 고쳐요. 그 답 때문에 빠진 것이 생기면 이어서 물어요. */
export function EditStep({
  held,
  first,
}: {
  readonly held: MyListing;
  readonly first: Step;
}): React.ReactElement {
  const t = useTranslations("sell");
  const router = useRouter();
  const { listing, state } = held;
  const { listing_id: id } = listing;
  const reread = useReread(id);
  const signed = photosOf(held);
  const writing = useWriting(`gongzzang:listing:${id}:${listing.version}:${first}`, () => {
    const answers = toEdit(held, first, signed);
    // 무엇을 내놓는지부터 없는 옛 매물은 그것부터예요.
    const step = (first === "advertised" && firstLacking(answers)) || first;
    return { answers, step, fixing: true };
  });
  const { draft, answers, go, register } = writing;
  const uploads = useUploads(writing);
  const { step } = draft;
  const fills = first === "advertised";
  // 꼭 말할 것을 채운 고침이 곧 아직 내놓고 있다는 답이에요.
  const answersIt = fills && isAsked(held) && state.revision === "none";
  const leave = (to: string) => {
    writing.forget();
    router.push(to as Route);
  };
  const out = () => leave(ROUTES.me.listing(id));
  const save = useMutation({
    mutationFn: async () => {
      if (!isSaid(answers)) throw new Error("unsaid");
      await editListing(listing, answers);
    },
    onSuccess: async () => {
      toast(t(answersIt ? "manage.still.done" : "done.edit"));
      leave(answers.advertises === "owner" ? ROUTES.me.agentFor(id) : ROUTES.me.listing(id));
      await reread();
    },
    onError: (error) => {
      if (!isMoved(error)) return;
      toast(t("notSaved.moved"), { done: false });
      void reread();
    },
  });
  const next = () => {
    const to = stepAfter(step, answers, true);
    if (to !== "check") return go(to, true);
    if (isSaid(answers)) save.mutate();
  };
  const back = { onBack: out };
  // 서명된 주소는 잠깐만 열려요: 남겨 둔 사진은 지금 것으로 보여요.
  const srcOf = new Map(signed.map(({ key, src }) => [key, src]));
  const shown = {
    ...writing,
    answers: {
      ...answers,
      photos: answers.photos.map(({ key, src }) => ({ key, src: srcOf.get(key) ?? src })),
    },
  };
  return (
    <Asking
      title={t("manage.title")}
      {...back}
      {...(!useNarrow() && { onClose: out })}
      step={step}
      writing={shown}
      uploads={uploads}
      note={
        save.error && !isMoved(save.error) ? (
          <NotSaved of={save.error} writing={writing} />
        ) : (
          // 고친 것이 바로 나가면 아직 내놓고 있다는 답이 돼요. 모르고 다시 보이게 하지 않도록 먼저 말해요.
          state.hidden === "unanswered" &&
          state.revision === "none" &&
          (fills || !lacksAdvertised(held)) && (
            <Alert color="blue" icon="bell">
              {t("shownAgain")}
            </Alert>
          )
        )
      }
      onSubmit={next}
      footer={
        <Button
          block
          size="l"
          type="submit"
          loading={
            save.isPending || save.isSuccess || register.loading || uploads.waiting.length > 0
          }
        >
          {t(answersIt ? "manage.still.yes" : "go.fixed")}
        </Button>
      }
    />
  );
}
