"use client";

import { use } from "react";
import { ListingReviewItemPage } from "../../../../screens/ListingReviewItemPage";
import { useConsole } from "../../../../parts/Console";

export default function Page({ params }: PageProps<"/listings/[id]">) {
  const { client, me } = useConsole();
  const { id } = use(params);
  return <ListingReviewItemPage client={client} listingId={id} photos={me.photos} />;
}
