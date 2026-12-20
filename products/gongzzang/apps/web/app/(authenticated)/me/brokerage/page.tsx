import { getTranslations } from "next-intl/server";
import { BrokerageClaim } from "@/components/brokerages/brokerage-claim";

/** `/me/brokerage` — 중개사 인증. 중개사무소에 속하면 매물을 올릴 수 있어요. */
export default async function BrokeragePage(): Promise<React.ReactElement> {
  const t = await getTranslations("brokerage.page");

  return (
    <main className="mx-auto max-w-xl px-4 py-8">
      <header className="mb-6">
        <h1 className="text-2xl font-bold text-[var(--color-ink)]">{t("title")}</h1>
        <p className="mt-2 text-sm text-[var(--color-muted)]">{t("description")}</p>
      </header>
      <BrokerageClaim />
    </main>
  );
}
