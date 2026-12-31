import type { ReactNode } from "react";
import { Console } from "../../parts/Console";
import { arrived } from "../../server/staff";

export default async function ConsoleLayout({ children }: { children: ReactNode }) {
  // Unanswered, the screen asks for itself and says so.
  const known = await arrived().catch((error: unknown) => {
    console.error("[session] who is signed in could not be read:", error);
    return { first: undefined };
  });
  return <Console {...known}>{children}</Console>;
}
