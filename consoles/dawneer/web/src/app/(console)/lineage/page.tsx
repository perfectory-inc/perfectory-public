"use client";

import { ReviewListPage } from "../../../screens/ReviewListPage";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { client } = useConsole();
  return <ReviewListPage client={client} />;
}
