"use client";

import { use } from "react";
import { TalkReportPage } from "../../../../screens/TalkReportPages";
import { useConsole } from "../../../../parts/Console";

export default function Page({ params }: PageProps<"/talk-reports/[id]">) {
  const { client } = useConsole();
  const { id } = use(params);
  return <TalkReportPage client={client} reportId={id} />;
}
