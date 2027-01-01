"use client";

import { useSearchParams } from "next/navigation";
import { DocumentListPage } from "../../../screens/DocumentPages";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { client } = useConsole();
  const search = useSearchParams();
  return <DocumentListPage client={client} query={search.toString()} />;
}
