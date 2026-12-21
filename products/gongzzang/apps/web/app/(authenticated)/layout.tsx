import { SiteFrame } from "@/components/layout/site-frame";
import { isReadOnlyPreview } from "@/lib/preview";
import { requireSession } from "@/lib/session/require-session";

export const dynamic = "force-dynamic";

/** A member's pages: the session is required (no session goes to sign-in). */
export default async function AuthenticatedLayout({ children }: { children: React.ReactNode }) {
  return (
    <SiteFrame session={isReadOnlyPreview() ? null : await requireSession()}>{children}</SiteFrame>
  );
}
