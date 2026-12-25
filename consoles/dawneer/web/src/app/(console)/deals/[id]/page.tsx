"use client";

import { use } from "react";
import { DealPage } from "../../../../screens/DealPage";
import { useConsole } from "../../../../parts/Console";

export default function Page({ params }: PageProps<"/deals/[id]">) {
  const { client, me } = useConsole();
  const { id } = use(params);
  return <DealPage client={client} requestId={id} me={me} />;
}
