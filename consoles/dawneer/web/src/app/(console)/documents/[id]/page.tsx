"use client";

import { use } from "react";
import { DocumentPage } from "../../../../screens/DocumentPages";

export default function Page({ params }: PageProps<"/documents/[id]">) {
  const { id } = use(params);
  return <DocumentPage documentId={id} />;
}
