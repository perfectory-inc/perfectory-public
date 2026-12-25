"use client";

import { use } from "react";
import { ReportItemPage } from "../../../../../screens/ReportItemPage";
import { useConsole } from "../../../../../parts/Console";

export default function Page({ params }: PageProps<"/reports/[listing]/[id]">) {
  const { client } = useConsole();
  const { listing, id } = use(params);
  return <ReportItemPage client={client} listingId={listing} reportId={id} />;
}
