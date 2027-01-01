"use client";

import { use } from "react";
import { DocumentPage } from "../../../../screens/DocumentPages";
import { useConsole } from "../../../../parts/Console";

export default function Page({ params }: PageProps<"/documents/[id]">) {
  const { client } = useConsole();
  const { id } = use(params);
  return <DocumentPage client={client} documentId={id} />;
}
