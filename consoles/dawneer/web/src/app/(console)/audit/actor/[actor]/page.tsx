"use client";

import { use } from "react";
import { AuditPage } from "../../../../../screens/AuditPage";

export default function Page({ params }: PageProps<"/audit/actor/[actor]">) {
  const { actor } = use(params);
  return <AuditPage actor={actor} objectType={null} objectId={null} />;
}
