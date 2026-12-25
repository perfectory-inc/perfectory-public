/** @jsxImportSource @perfectory/ui */
"use client";

import { Button, toast, useNarrow } from "@perfectory/ui";
import { useMutation } from "@tanstack/react-query";
import type { Route } from "next";
import { useRouter } from "next/navigation";
import { useTranslations } from "next-intl";
import { isSaid, type Step, stepAfter } from "@/lib/listings/answers";
import { actOnListing, editListing, type MyListing } from "@/lib/listings/mutations";
import { answersOf } from "@/lib/listings/schema";
import { ROUTES } from "@/lib/routes";
import { Asking } from "./asking";
import { isMoved, NotSaved } from "./not-saved";
import { nextOf } from "./standing";
import { useUploads } from "./uploads";
import { photosOf, useReread } from "./use-act";
import { useWriting } from "./writing";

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
  const writing = useWriting(`gongzzang:listing:${id}:${listing.version}:${first}`, () => ({
    answers: answersOf(listing, signed),
    step: first,
    fixing: true,
  }));
  const { draft, answers, change, go, register } = writing;
  const uploads = useUploads(change);
  const { step } = draft;
  const out = () => {
    writing.forget();
    router.push(ROUTES.me.listing(id) as Route);
  };
  const save = useMutation({
    mutationFn: async () => {
      if (!isSaid(answers)) throw new Error("unsaid");
      const made = await editListing(listing, answers);
      // 보이고 있던 중개 매물은 물어볼 것이 없어 고친 것도 바로 올라가요.
      const straight =
        state.publication === "published" &&
        state.revision === "none" &&
        nextOf(held) === "publish";
      if (straight) await actOnListing(made.listing, { step: "publish" });
    },
    onSuccess: async () => {
      toast(t("done.edit"));
      out();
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
      note={save.error && !isMoved(save.error) && <NotSaved of={save.error} writing={writing} />}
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
          {t("go.fixed")}
        </Button>
      }
    />
  );
}
