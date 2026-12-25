"use client";

import { use } from "react";
import { AuditPage } from "../../../../../../screens/AuditPage";
import { useConsole } from "../../../../../../parts/Console";

export default function Page({ params }: PageProps<"/audit/object/[type]/[id]">) {
  const { client } = useConsole();
  const { type, id } = use(params);
  return <AuditPage client={client} actor={null} objectType={type} objectId={decodeURIComponent(id)} />;
}
