"use client";

import { toast } from "@perfectory/ui";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useCallback } from "react";
import { refusalDetail } from "@/lib/api/refusal";
import sellSavedWords from "@/lib/i18n/messages/sell-saved.ko.json";
import { translationsFrom } from "@/lib/i18n/translations";
import {
  actOnListing,
  editListing,
  type MemberAction,
  MY_LISTINGS_KEY,
  type MyListing,
  newestListingKey,
} from "@/lib/listings/mutations";
import { answersOf, type Photo, type SaidAnswers } from "@/lib/listings/schema";
import { isMoved } from "./not-saved";
import { undoOf } from "./standing";

const useTranslations = translationsFrom(sellSavedWords);

/** 매물이 바뀐 뒤: 목록과 그 매물을 다시 읽어요. */
export function useReread(id: string): () => Promise<void> {
  const queryClient = useQueryClient();
  return useCallback(async () => {
    void queryClient.invalidateQueries({ queryKey: MY_LISTINGS_KEY });
    await queryClient.invalidateQueries({ queryKey: newestListingKey(id) });
  }, [queryClient, id]);
}

/** 매물의 사진과 그 서명된 주소. */
export const photosOf = ({ photos }: MyListing): Photo[] =>
  photos?.items.map(({ key, url }) => ({ key, src: url })) ?? [];

/** 매물에 하는 일 하나. `again` 이면 같은 내용으로 새 판을 만든 뒤에 해요: 돌려보냈거나 내린 매물이에요. */
export function useAct(held: MyListing) {
  const t = useTranslations("sell");
  const { listing, state } = held;
  const reread = useReread(listing.listing_id);
  return useMutation({
    mutationFn: async ({ to, again = false }: { to: MemberAction; again?: boolean }) => {
      const answers = answersOf(listing, photosOf(held)) as SaidAnswers;
      const now = again ? (await editListing(listing, answers)).listing : listing;
      return actOnListing(now, to);
    },
    onSuccess: (_, { to }) => {
      const done =
        to.step === "close" && to.reason === "sold"
          ? "sold"
          : to.step === "discard" && undoOf(state) === "revert"
            ? "revert"
            : to.step;
      toast(t(`done.${done}`));
    },
    onError: (error) =>
      toast(isMoved(error) ? t("notSaved.moved") : refusalDetail(error, t("notSaved.act")), {
        done: false,
      }),
    onSettled: reread,
  });
}
