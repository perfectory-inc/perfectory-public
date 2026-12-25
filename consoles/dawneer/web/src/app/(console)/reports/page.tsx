"use client";

import { ReportListPage } from "../../../screens/ReportListPage";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { client } = useConsole();
  return <ReportListPage client={client} />;
}
