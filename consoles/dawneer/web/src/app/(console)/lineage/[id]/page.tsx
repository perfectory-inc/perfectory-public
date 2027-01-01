"use client";

import { use } from "react";
import { ReviewItemPage } from "../../../../screens/ReviewItemPage";
import { useConsole } from "../../../../parts/Console";

export default function Page({ params }: PageProps<"/lineage/[id]">) {
  const { me } = useConsole();
  const { id } = use(params);
  return <ReviewItemPage itemId={id} me={me.sub} />;
}
