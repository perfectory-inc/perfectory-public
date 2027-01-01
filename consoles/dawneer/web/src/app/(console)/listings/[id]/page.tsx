"use client";

import { use } from "react";
import { ListingReviewItemPage } from "../../../../screens/ListingReviewItemPage";
import { useConsole } from "../../../../parts/Console";

export default function Page({ params }: PageProps<"/listings/[id]">) {
  const { me } = useConsole();
  const { id } = use(params);
  return <ListingReviewItemPage listingId={id} photos={me.photos} />;
}
