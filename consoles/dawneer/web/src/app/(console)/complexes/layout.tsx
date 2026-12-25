"use client";

import { useSelectedLayoutSegments } from "next/navigation";
import { ComplexesPage } from "../../../screens/ComplexesPage";
import { useConsole } from "../../../parts/Console";

/** The list stays as it was while one of it is opened and closed, so the screen is here and its addresses are empty. */
export default function Layout() {
  const { client } = useConsole();
  const [opened = null] = useSelectedLayoutSegments();
  return <ComplexesPage client={client} complexId={opened} />;
}
