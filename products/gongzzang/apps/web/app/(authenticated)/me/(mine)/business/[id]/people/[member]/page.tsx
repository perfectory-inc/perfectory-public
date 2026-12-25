import { PersonPanel } from "@/screens/me/person-panel";

/** `/me/business/<번호>/people/<회원>` — 사무소의 한 사람. */
export default async function PersonPage({
  params,
}: {
  params: Promise<{ id: string; member: string }>;
}): Promise<React.ReactElement> {
  const { id, member } = await params;
  return <PersonPanel key={member} id={id} member={member} />;
}
