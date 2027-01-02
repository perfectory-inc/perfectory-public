import { IdentityReturned } from "@/screens/gate/identity-returned";

/** 본인인증 창이 끝나고 돌아오는 화면: 창의 거래 번호를 연 화면에 알리고 창을 닫아요. */
export default async function IdentityReturnPage({
  searchParams,
}: {
  searchParams: Promise<{ web_transaction_id?: string }>;
}) {
  const { web_transaction_id } = await searchParams;
  return <IdentityReturned transaction={web_transaction_id ?? null} />;
}
