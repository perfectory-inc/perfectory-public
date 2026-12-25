"use client";

import { HeldPage } from "../../../screens/HeldPage";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { client, me } = useConsole();
  return <HeldPage client={client} me={me} />;
}
