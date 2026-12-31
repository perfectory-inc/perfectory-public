import { optionalSession } from "@/lib/session/current-session";
import { Find } from "@/screens/find/find";
import { Frame } from "@/screens/frame/frame";

export const dynamic = "force-dynamic";

/**
 * The pages anyone browses without signing in (owner 2026-12-21): the map and list, a listing's link, the industrial
 * complexes. A signed-in member sees them as a member; asking, listing, alerts and one's own pages stay a member's.
 *
 * The map is theirs together: going from one listing's address to another does not build it anew.
 */
export default async function BrowseLayout({ children }: { children: React.ReactNode }) {
  return (
    <Frame session={await optionalSession()}>
      {children}
      <Find />
    </Frame>
  );
}
