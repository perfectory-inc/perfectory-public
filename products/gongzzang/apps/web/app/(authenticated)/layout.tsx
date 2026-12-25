import { currentSession } from "@/lib/session/current-session";
import { Frame } from "@/screens/frame/frame";
import { NeedLogin } from "@/screens/frame/need-login";

export const dynamic = "force-dynamic";

/** A member's pages. With no session the address stays and the panel says to sign in. */
export default async function AuthenticatedLayout({ children }: { children: React.ReactNode }) {
  const session = await currentSession();
  return <Frame session={session}>{session ? children : <NeedLogin />}</Frame>;
}
