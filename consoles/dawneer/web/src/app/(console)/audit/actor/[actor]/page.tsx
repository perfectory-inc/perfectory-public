"use client";

import { use } from "react";
import { AuditPage } from "../../../../../screens/AuditPage";
import { useConsole } from "../../../../../parts/Console";

export default function Page({ params }: PageProps<"/audit/actor/[actor]">) {
  const { client } = useConsole();
  const { actor } = use(params);
  return <AuditPage client={client} actor={actor} objectType={null} objectId={null} />;
}
