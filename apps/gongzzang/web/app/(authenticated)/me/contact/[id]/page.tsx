import { Talk } from "@/screens/talks/talk";

/** `/me/contact/<번호>`: 대화 하나. 나눈 사람만 읽을 수 있는지는 플랫폼이 정해요. */
export default async function TalkPage({ params }: { params: Promise<{ id: string }> }) {
  const { id } = await params;
  return <Talk id={id} />;
}
