"use client";

/**
 * The screens not yet moved onto the new frame. Each comes after the frame, not with it: it is built of the earlier
 * parts, and together they are past what a route may load first (.size-limit.mjs). A line here goes when its screen does.
 */

import dynamic from "next/dynamic";

export const ListingsBrowse = dynamic(() =>
  import("./listings/listings-browse").then((loaded) => loaded.ListingsBrowse),
);
export const ComplexList = dynamic(() =>
  import("./complexes/complex-list").then((loaded) => loaded.ComplexList),
);
export const MyListings = dynamic(() =>
  import("./listings/my-listings").then((loaded) => loaded.MyListings),
);
export const ListingForm = dynamic(() =>
  import("./listings/listing-form").then((loaded) => loaded.ListingForm),
);
export const EditListing = dynamic(() =>
  import("./listings/edit-listing").then((loaded) => loaded.EditListing),
);
export const BookmarkList = dynamic(() =>
  import("./bookmarks/bookmark-list").then((loaded) => loaded.BookmarkList),
);
