import { getTranslations } from "next-intl/server";
import { MyBrokerages } from "@/components/brokerages/brokerage-claim";
import { MyBusinesses } from "@/components/businesses/business-claim";
import { ClaimChoice } from "@/components/members/claim-choice";

/** `/me/brokerage` — 중개사 인증과 사업자 인증. 중개사무소에 속하거나 사업자 대표로 인증되면 매물을 올릴 수 있어요. */
export default async function BrokeragePage(): Promise<React.ReactElement> {
  const t = await getTranslations("brokerage.page");

  return (
    <main className="mx-auto flex max-w-xl flex-col gap-8 px-4 py-8">
      <header>
        <h1 className="text-2xl font-bold text-ink">{t("title")}</h1>
        <p className="mt-2 text-sm text-muted">{t("description")}</p>
      </header>
      <MyBrokerages />
      <MyBusinesses />
      <ClaimChoice />
    </main>
  );
}
