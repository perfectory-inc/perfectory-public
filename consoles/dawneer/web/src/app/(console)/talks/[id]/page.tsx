"use client";

import { use } from "react";
import { TalkPage } from "../../../../screens/TalkPages";
import { useConsole } from "../../../../parts/Console";

export default function Page({ params }: PageProps<"/talks/[id]">) {
  const { client, me } = useConsole();
  const { id } = use(params);
  return <TalkPage client={client} conversationId={id} me={me} />;
}
