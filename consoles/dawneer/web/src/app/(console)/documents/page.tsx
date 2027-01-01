"use client";

import { useSearchParams } from "next/navigation";
import { DocumentListPage } from "../../../screens/DocumentPages";

export default function Page() {
  const search = useSearchParams();
  return <DocumentListPage query={search.toString()} />;
}
