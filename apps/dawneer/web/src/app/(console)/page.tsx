"use client";

import { redirect } from "next/navigation";
import { useConsole } from "../../parts/Console";

/** The console's own address opens each person's first menu. */
export default function Page() {
  redirect(useConsole().home);
}
