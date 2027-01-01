"use client";

import { use } from "react";
import { ReportItemPage } from "../../../../../screens/ReportItemPage";

export default function Page({ params }: PageProps<"/reports/[listing]/[id]">) {
  const { listing, id } = use(params);
  return <ReportItemPage listingId={listing} reportId={id} />;
}
