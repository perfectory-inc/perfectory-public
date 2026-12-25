import { HeldListing } from "@/screens/sell/held-listing";

/** `/me/listings/<번호>`: 내 매물 하나. 소유자와 그 사무소만 읽을 수 있는지는 플랫폼이 정해요. */
export default async function HeldListingPage({ params }: { params: Promise<{ id: string }> }) {
  const { id } = await params;
  return <HeldListing id={id} />;
}
