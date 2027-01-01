"use client";

import { use } from "react";
import { DealPage } from "../../../../screens/DealPage";
import { useConsole } from "../../../../parts/Console";

export default function Page({ params }: PageProps<"/deals/[id]">) {
  const { me } = useConsole();
  const { id } = use(params);
  return <DealPage requestId={id} me={me} />;
}
