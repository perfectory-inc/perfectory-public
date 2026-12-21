import { SiteFrame } from "@/components/layout/site-frame";
import { isReadOnlyPreview } from "@/lib/preview";
import { optionalSession } from "@/lib/session/require-session";

export const dynamic = "force-dynamic";

/**
 * The pages anyone browses without signing in (owner 2026-12-21): the map and list, a listing's link, the industrial
 * complexes. A signed-in member sees them as a member; asking, listing, alerts and one's own pages stay a member's.
 */
export default async function BrowseLayout({ children }: { children: React.ReactNode }) {
  return (
    <SiteFrame session={isReadOnlyPreview() ? null : await optionalSession()}>{children}</SiteFrame>
  );
}
