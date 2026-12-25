"use client";

import { TermsPage } from "../../../screens/TermsPage";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { client, me } = useConsole();
  return <TermsPage client={client} me={me.sub} />;
}
