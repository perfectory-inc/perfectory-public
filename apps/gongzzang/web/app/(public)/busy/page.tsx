import { sanitizeReturnTo } from "@/lib/url";
import { Busy } from "@/screens/gate/stopped";

/** What `proxy.ts` shows a person whose address asked too much in a minute. `to` is where the button tries again. */
export default async function BusyPage({
  searchParams,
}: {
  searchParams: Promise<{ to?: string }>;
}) {
  const { to } = await searchParams;
  return <Busy to={sanitizeReturnTo(to)} />;
}
