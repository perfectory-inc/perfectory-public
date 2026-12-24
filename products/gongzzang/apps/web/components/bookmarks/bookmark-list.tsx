"use client";

import { Button, QueryState } from "@gongzzang/ui";
import { useMutation, useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslations } from "next-intl";
import { toast } from "sonner";

import { ListingCard } from "@/components/listings/listing-card";
import { BOOKMARKS_QUERY_KEY, fetchMyBookmarks, removeBookmark } from "@/lib/listings/bookmarks";
import { fetchListing, listingPanelKey } from "@/lib/listings/platform";

/** 관심 매물: 담은 매물마다 플랫폼 매물을 읽어 목록 카드로 보여 줘요. 내려간 매물은 뺄 수 있게 한 줄로 남겨요. */
export function BookmarkList(): React.ReactElement {
  const t = useTranslations("bookmark");
  const tList = useTranslations("bookmark.list");
  const qc = useQueryClient();
  const bookmarks = useQuery({ queryKey: BOOKMARKS_QUERY_KEY, queryFn: fetchMyBookmarks });
  // The listing panel's own read, under its key: a card opened here is already loaded.
  const listings = useQueries({
    queries: (bookmarks.data ?? []).map((b) => ({
      queryKey: listingPanelKey(b.listing_id),
      queryFn: ({ signal }: { signal: AbortSignal }) => fetchListing(b.listing_id, signal),
      staleTime: 5 * 60_000,
    })),
  });
  const remove = useMutation({
    mutationFn: removeBookmark,
    onSuccess() {
      toast.success(t("removed"));
      void qc.invalidateQueries({ queryKey: BOOKMARKS_QUERY_KEY });
    },
    onError() {
      toast.error(t("error"));
    },
  });

  return (
    <QueryState read={bookmarks} failed={tList("loadError")} empty={tList("empty")}>
      {(kept) => (
        <ul className="space-y-3">
          {kept.map((b, i) => {
            const listing = listings[i];
            return (
              <li key={b.listing_id}>
                {listing && (
                  <QueryState
                    read={listing}
                    failed={tList("listingFailed")}
                    empty={
                      <div className="flex items-center justify-between rounded-md border border-hairline px-4 py-3">
                        <span className="text-sm text-muted">{tList("gone")}</span>
                        <Button
                          type="button"
                          variant="ghost"
                          size="sm"
                          disabled={remove.isPending}
                          onClick={() => remove.mutate(b.listing_id)}
                        >
                          {tList("remove")}
                        </Button>
                      </div>
                    }
                  >
                    {(shown) => <ListingCard data={shown.listing} />}
                  </QueryState>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </QueryState>
  );
}
