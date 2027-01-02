import { Deal } from "@/screens/deals/deal";

/** `/me/contact/deal/<번호>`: 내 의뢰 하나. */
export default async function DealPage({ params }: { params: Promise<{ id: string }> }) {
  const { id } = await params;
  return <Deal id={id} />;
}
