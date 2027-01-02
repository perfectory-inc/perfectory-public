"use client";

import { use } from "react";
import { DealSendPage } from "../../../../../screens/DealSendPage";
import { useConsole } from "../../../../../parts/Console";

export default function Page({ params }: PageProps<"/deals/[id]/send">) {
  const { client, me } = useConsole();
  const { id } = use(params);
  return <DealSendPage client={client} requestId={id} me={me} />;
}
