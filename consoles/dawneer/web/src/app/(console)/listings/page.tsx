"use client";

import { ListingReviewListPage } from "../../../screens/ListingReviewListPage";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { client } = useConsole();
  return <ListingReviewListPage client={client} />;
}
