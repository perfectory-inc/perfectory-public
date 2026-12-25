import { OrganizationPanel } from "@/screens/me/organization-panel";

/** `/me/business/<번호>` — 내 소속 하나. */
export default async function OrganizationPage({
  params,
}: {
  params: Promise<{ id: string }>;
}): Promise<React.ReactElement> {
  const { id } = await params;
  return <OrganizationPanel key={id} id={id} />;
}
