"use client";

import { HeldPage } from "../../../screens/HeldPage";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { me } = useConsole();
  return <HeldPage me={me} />;
}
