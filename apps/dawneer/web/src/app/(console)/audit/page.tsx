"use client";

import { AuditPage } from "../../../screens/AuditPage";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { client } = useConsole();
  return <AuditPage client={client} actor={null} objectType={null} objectId={null} />;
}
