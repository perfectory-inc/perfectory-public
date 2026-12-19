/**
 * 관심 매물: 회원 서비스의 관심(`listing`)을 공짱 API 가 옮겨 줘요. id 는 플랫폼 매물 id 예요.
 */

import { z } from "zod";
import { apiProxyClient } from "@/lib/api/api-proxy-client.generated";

export const BOOKMARKS_QUERY_KEY = ["bookmarks"] as const;

const MyBookmarksSchema = z.object({
  listings: z.array(z.object({ listing_id: z.string(), created_at: z.string() })),
});

export type Bookmark = z.infer<typeof MyBookmarksSchema>["listings"][number];

/** `GET /me/bookmarks` — 내가 담은 매물, 회원 서비스가 주는 순서대로. */
export async function fetchMyBookmarks(): Promise<Bookmark[]> {
  const json = await apiProxyClient.myBookmarks.getJson<unknown>();
  return MyBookmarksSchema.parse(json).listings;
}

/** `POST /listings/:id/bookmark` — 멱등, 이미 담았으면 그대로. */
export async function addBookmark(listingId: string): Promise<void> {
  await apiProxyClient.listingBookmark.post({ id: listingId });
}

/** `DELETE /listings/:id/bookmark` — 멱등, 없어도 성공. */
export async function removeBookmark(listingId: string): Promise<void> {
  await apiProxyClient.listingBookmark.delete({ id: listingId });
}
