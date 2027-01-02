"use client";

import { TalksPage } from "../../../screens/TalkPages";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { client, me } = useConsole();
  return <TalksPage client={client} me={me} />;
}
