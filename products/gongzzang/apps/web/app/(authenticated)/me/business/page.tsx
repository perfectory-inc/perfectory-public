import { Verify } from "@/screens/business/verify";

/** `/me/business` — 사업자 인증. `?more` 면 이미 소속이 있어도 다른 사업자를 인증해요. */
export default async function BusinessPage({
  searchParams,
}: {
  searchParams: Promise<{ more?: string }>;
}): Promise<React.ReactElement> {
  const { more } = await searchParams;
  return <Verify more={more !== undefined} />;
}
