"use client";

import { DealsPage } from "../../../screens/DealsPage";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { me } = useConsole();
  return <DealsPage me={me} />;
}
