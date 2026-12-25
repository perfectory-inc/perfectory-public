"use client";

import { StaffPage } from "../../../screens/StaffPage";
import { useConsole } from "../../../parts/Console";

export default function Page() {
  const { client } = useConsole();
  return <StaffPage client={client} />;
}
