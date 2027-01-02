import { Lead } from "@/screens/leads/lead";

/** `/me/leads/<번호>`: 찾는 분의 조건 하나. `?propose` 면 우리 매물로 제안하기. */
export default async function LeadPage({ params }: { params: Promise<{ id: string }> }) {
  const { id } = await params;
  return <Lead id={id} />;
}
