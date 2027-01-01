"use client";

import { toast } from "@perfectory/ui";
import { photoSrc, storedPhoto } from "@perfectory/ui/photo-src";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { useCallback } from "react";
import { detailOf } from "@/lib/api/refusal";
import {
  actOnListing,
  editListing,
  type MemberAction,
  type MyListing,
  rereadListings,
} from "@/lib/listings/mutations";
import { answersOf, type Photo, type SaidAnswers } from "@/lib/listings/schema";
import { parcelMediaStore } from "@/lib/media/parcel-media";
import { useSend } from "@/lib/send";
import { isMoved } from "./not-saved";
import { undoOf } from "./standing";

/** 매물이 바뀐 뒤 부를 것. */
export function useReread(): () => Promise<void> {
  const queryClient = useQueryClient();
  return useCallback(() => rereadListings(queryClient), [queryClient]);
}

/** 매물의 사진과, 내게만 잠깐 열리는 그 주소. */
export const photosOf = ({ photos }: Pick<MyListing, "photos">): Photo[] =>
  photos?.items.map(({ key, pass }) => {
    const photo = storedPhoto(key, pass);
    return { key, src: photo ? photoSrc(parcelMediaStore(), photo) : "" };
  }) ?? [];

/** 매물에 하는 일 하나. `again` 이면 같은 내용으로 새 판을 만든 뒤에 해요: 돌려보냈거나 내린 매물이에요. */
export function useAct(held: MyListing) {
  const t = useTranslations("sell");
  const { listing, state } = held;
  const reread = useReread();
  return useSend({
    shows: "after",
    tells: "toast",
    failed: t("notSaved.act"),
    why: (error) => (isMoved(error) ? t("notSaved.moved") : detailOf(error)),
    send: async ({ to, again = false }: { to: MemberAction; again?: boolean }, once) => {
      const answers = answersOf(listing, photosOf(held)) as SaidAnswers;
      const now = again ? (await editListing(listing, answers)).listing : listing;
      return actOnListing(now, to, once);
    },
    done: (_, { to }) => {
      const done =
        to.step === "close" && to.reason === "sold"
          ? "sold"
          : to.step === "discard" && undoOf(state) === "revert"
            ? "revert"
            : to.step;
      toast(t(`done.${done}`));
    },
    reread,
  });
}
