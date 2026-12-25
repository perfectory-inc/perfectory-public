"use client";

import { notFound, useSearchParams } from "next/navigation";
import { use } from "react";
import { FLOW_TABS, flowFocus } from "../../../../lib/routes";
import { FlowPage } from "../../../../screens/FlowPage";
import { useConsole } from "../../../../parts/Console";

export default function Page({ params }: PageProps<"/flow/[tab]">) {
  const { client } = useConsole();
  const { tab } = use(params);
  const search = useSearchParams();
  const shown = FLOW_TABS.find(({ id }) => id === tab);
  if (!shown) notFound();
  return <FlowPage client={client} tab={shown.id} focus={flowFocus(search)} />;
}
