"use client";

import { use } from "react";
import { AuditPage } from "../../../../../../screens/AuditPage";

export default function Page({ params }: PageProps<"/audit/object/[type]/[id]">) {
  const { type, id } = use(params);
  return <AuditPage actor={null} objectType={type} objectId={decodeURIComponent(id)} />;
}
