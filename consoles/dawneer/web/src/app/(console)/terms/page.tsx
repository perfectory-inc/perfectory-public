"use client";

import { TermsPage } from "../../../screens/TermsPage";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { me } = useConsole();
  return <TermsPage me={me.sub} />;
}
