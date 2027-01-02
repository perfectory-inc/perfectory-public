"use client";

import { createContext, useContext } from "react";
import { useForgetTogether } from "@/lib/auth/log-out";

const SignedIn = createContext(false);

// The browser's one visitor, for the reads that run outside React (the panels' fetchers): set as the layout renders.
let signedIn = false;

/** Whether the page's visitor is signed in, as the layout read their session: a member's actions and reads follow it. */
export function SignedInProvider({
  signedIn: value,
  children,
}: {
  readonly signedIn: boolean;
  readonly children: React.ReactNode;
}): React.ReactElement {
  if (typeof window !== "undefined") signedIn = value;
  useForgetTogether();
  return <SignedIn.Provider value={value}>{children}</SignedIn.Provider>;
}

/** Whether the visitor is signed in (false outside a layout that says so). */
export function useSignedIn(): boolean {
  return useContext(SignedIn);
}

/** Whether this browser's visitor is signed in, for a read outside React (false until a layout says so). */
export function isSignedIn(): boolean {
  return signedIn;
}
