"use client";

import { Result } from "@perfectory/ui";
import { redirect } from "next/navigation";
import { useConsole } from "../../parts/Console";

/** The console's own address opens each person's first menu. */
export default function Page() {
  const { home } = useConsole();
  if (!home) return <Result title="불러오는 중입니다" />;
  redirect(home);
}
