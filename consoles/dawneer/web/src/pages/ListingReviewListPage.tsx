import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import type { DawneerClient } from "../api/client";
import { ApiError } from "../api/client";
import { ASSET_TYPE_LABEL, CATEGORY_LABEL, priceText, refusalMessage } from "../lib/listingReview";

/** Listings waiting for a reviewer, oldest submission first, page by page (root ADR-0658 §5). */
export function ListingReviewListPage({ client }: { client: DawneerClient }) {
  const [cursors, setCursors] = useState<string[]>([]);
  const cursor = cursors.at(-1);
  const page = useQuery({
    queryKey: ["review-listings", cursor ?? ""],
    queryFn: () => client.reviewListings(cursor),
  });

  return (
    <section>
      <h1 className="text-xl font-semibold">매물 검토</h1>
      <p className="mt-1 text-sm text-slate-500">
        제출된 매물을 오래된 것부터 봅니다. 게시하거나 사유를 적어 반려합니다.
      </p>
      {page.isPending && <p className="mt-6 text-slate-500">불러오는 중…</p>}
      {page.isError && (
        <p className="mt-6 text-red-700">
          {page.error instanceof ApiError ? refusalMessage(page.error.status, page.error.message) : page.error.message}
        </p>
      )}
      {page.data && (
        <>
          {page.data.listings.length === 0 ? (
            <p className="mt-6 text-slate-500">검토를 기다리는 매물이 없습니다.</p>
          ) : (
            <table className="mt-6 w-full rounded-lg bg-white text-sm shadow-sm">
              <thead className="text-left text-slate-500">
                <tr>
                  <th className="px-3 py-2">제출</th>
                  <th className="px-3 py-2">분류</th>
                  <th className="px-3 py-2">가격</th>
                  <th className="px-3 py-2">필지</th>
                  <th className="px-3 py-2">판</th>
                </tr>
              </thead>
              <tbody>
                {page.data.listings.map((listing) => (
                  <tr key={listing.listing_id} className="border-t border-slate-100 hover:bg-slate-50">
                    <td className="px-3 py-2">
                      <a href={`#/listings/${listing.listing_id}`} className="text-blue-700 hover:underline">
                        {new Date(listing.updated_at).toLocaleString("ko-KR")}
                      </a>
                    </td>
                    <td className="px-3 py-2">
                      {(listing.category && CATEGORY_LABEL[listing.category]) ?? "—"} ·{" "}
                      {ASSET_TYPE_LABEL[listing.asset_type]}
                    </td>
                    <td className="px-3 py-2">{priceText(listing)}</td>
                    <td className="px-3 py-2 font-mono">{listing.primary_pnu ?? "—"}</td>
                    <td className="px-3 py-2">{listing.version}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
          <div className="mt-4 flex gap-2">
            <button
              type="button"
              disabled={cursors.length === 0}
              onClick={() => setCursors(cursors.slice(0, -1))}
              className="rounded border border-slate-300 px-3 py-1 text-sm disabled:opacity-40"
            >
              이전
            </button>
            <button
              type="button"
              disabled={!page.data.next_cursor}
              onClick={() => page.data.next_cursor && setCursors([...cursors, page.data.next_cursor])}
              className="rounded border border-slate-300 px-3 py-1 text-sm disabled:opacity-40"
            >
              다음
            </button>
          </div>
        </>
      )}
    </section>
  );
}
