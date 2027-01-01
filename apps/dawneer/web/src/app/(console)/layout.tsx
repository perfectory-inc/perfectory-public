import type { ReactNode } from "react";
import { Console } from "../../parts/Console";
import { signedIn } from "../../server/staff";

export default async function ConsoleLayout({ children }: { children: ReactNode }) {
  // Unanswered, the screen asks for itself and says so.
  const first = await signedIn().catch((error: unknown) => {
    console.error("[session] who is signed in could not be read:", error);
    return undefined;
  });
  return <Console first={first}>{children}</Console>;
}
