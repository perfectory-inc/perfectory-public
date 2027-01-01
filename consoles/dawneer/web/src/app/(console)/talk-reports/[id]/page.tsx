"use client";

import { use } from "react";
import { TalkReportPage } from "../../../../screens/TalkReportPages";

export default function Page({ params }: PageProps<"/talk-reports/[id]">) {
  const { id } = use(params);
  return <TalkReportPage reportId={id} />;
}
