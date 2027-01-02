"use client";

import { DealsPage } from "../../../screens/DealsPage";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { client, me } = useConsole();
  return <DealsPage client={client} me={me} />;
}
