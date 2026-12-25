import { InvitePanel } from "@/screens/me/invite-panel";

/** `/me/business/<번호>/invite` — 사무소로 부르는 링크. */
export default async function InvitePage({
  params,
}: {
  params: Promise<{ id: string }>;
}): Promise<React.ReactElement> {
  const { id } = await params;
  return <InvitePanel key={id} id={id} />;
}
