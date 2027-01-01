"use client";

import { TalkReportListPage } from "../../../screens/TalkReportPages";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { client } = useConsole();
  return <TalkReportListPage client={client} />;
}
