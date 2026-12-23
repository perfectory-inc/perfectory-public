"use client";

import { Button } from "@gongzzang/ui";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Heart, RotateCw } from "lucide-react";
import { useTranslations } from "next-intl";
import { toast } from "sonner";

import {
  addBookmark,
  BOOKMARKS_QUERY_KEY,
  fetchMyBookmarks,
  removeBookmark,
} from "@/lib/listings/bookmarks";
import { useSignedIn } from "@/lib/session/signed-in";

/** 매물을 관심 매물에 담고 빼는 하트. 로그인하지 않았으면 그리지 않아요. */
export function BookmarkButton({ listingId }: { listingId: string }) {
  const signedIn = useSignedIn();
  if (!signedIn) return null;
  return <Toggle listingId={listingId} />;
}

function Toggle({ listingId }: { listingId: string }) {
  const t = useTranslations("bookmark");
  const qc = useQueryClient();
  const bookmarks = useQuery({ queryKey: BOOKMARKS_QUERY_KEY, queryFn: fetchMyBookmarks });
  const on = bookmarks.data?.some((b) => b.listing_id === listingId) ?? false;
  const toggle = useMutation({
    mutationFn: () => (on ? removeBookmark(listingId) : addBookmark(listingId)),
    onSuccess() {
      toast.success(on ? t("removed") : t("added"));
      void qc.invalidateQueries({ queryKey: BOOKMARKS_QUERY_KEY });
    },
    onError() {
      toast.error(t("error"));
    },
  });
  // An empty heart would say the listing is not kept, which nobody knows.
  if (bookmarks.isLoadingError)
    return (
      <Button
        type="button"
        variant="ghost"
        size="icon"
        aria-label={t("ariaLoadFailed")}
        title={t("ariaLoadFailed")}
        onClick={() => void bookmarks.refetch()}
      >
        <RotateCw className="h-5 w-5" aria-hidden="true" />
      </Button>
    );
  return (
    <Button
      type="button"
      variant="ghost"
      size="icon"
      aria-pressed={on}
      aria-label={on ? t("ariaRemove") : t("ariaAdd")}
      disabled={bookmarks.isLoading || toggle.isPending}
      onClick={() => toggle.mutate()}
    >
      <Heart
        className={`h-5 w-5 ${on ? "fill-[var(--color-primary)] text-[var(--color-primary)]" : ""}`}
        aria-hidden="true"
      />
    </Button>
  );
}
