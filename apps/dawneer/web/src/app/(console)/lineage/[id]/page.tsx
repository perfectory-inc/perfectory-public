"use client";

import { use } from "react";
import { ReviewItemPage } from "../../../../screens/ReviewItemPage";
import { useConsole } from "../../../../parts/Console";

export default function Page({ params }: PageProps<"/lineage/[id]">) {
  const { client, me } = useConsole();
  const { id } = use(params);
  return <ReviewItemPage client={client} itemId={id} me={me.sub} />;
}
