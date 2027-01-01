import { currentMember } from "@/lib/session/members";
import { Frame } from "@/screens/frame/frame";
import { NeedLogin } from "@/screens/frame/need-login";

export const dynamic = "force-dynamic";

/** A member's pages. With no session the address stays and the panel says to sign in; where it cannot be read, each
 *  part says what it could not show. */
export default async function AuthenticatedLayout({ children }: { children: React.ReactNode }) {
  const session = await currentMember();
  return <Frame session={session}>{session === null ? <NeedLogin /> : children}</Frame>;
}
