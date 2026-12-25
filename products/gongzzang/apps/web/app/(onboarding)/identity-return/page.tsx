import { getTranslations } from "next-intl/server";
import { IdentityReturned } from "@/components/members/identity-returned";

/** 본인인증 창이 끝나고 돌아오는 화면: 창의 거래 번호를 연 화면에 알리고 창을 닫아요. */
export default async function IdentityReturnPage({
  searchParams,
}: {
  searchParams: Promise<{ web_transaction_id?: string }>;
}) {
  const t = await getTranslations("identity");
  const params = await searchParams;
  return (
    <IdentityReturned
      webTransactionId={params.web_transaction_id ?? null}
      message={t("returned")}
    />
  );
}
