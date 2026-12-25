"use client";

/**
 * The screens not yet moved onto the new frame. Each comes after the frame, not with it: it is built of the earlier
 * parts, and together they are past what a route may load first (.size-limit.mjs). A line here goes when its screen does.
 */

import dynamic from "next/dynamic";

export const BookmarkList = dynamic(
  () => import("./bookmarks/bookmark-list").then((loaded) => loaded.BookmarkList),
  { loading: () => null },
);
