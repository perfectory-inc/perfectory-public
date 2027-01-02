"use client";

import { useSelectedLayoutSegments } from "next/navigation";
import { MemberPage } from "../../../screens/MemberPage";
import { useConsole } from "../../../parts/Console";

/** The list stays as it was while one of it is opened and closed, so the screen is here and its addresses are empty. */
export default function Layout() {
  const { client, me } = useConsole();
  const [opened = null] = useSelectedLayoutSegments();
  return <MemberPage client={client} opened={opened} me={me} />;
}
