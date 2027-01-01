"use client";

import { TalksPage } from "../../../screens/TalkPages";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { me } = useConsole();
  return <TalksPage me={me} />;
}
