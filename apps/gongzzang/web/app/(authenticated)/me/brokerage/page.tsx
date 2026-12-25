import { getTranslations } from "next-intl/server";
import { MyOrganizations } from "@/components/organizations/my-organizations";

/** `/me/brokerage` — 중개사·사업자 인증: 내 신청과 소속. 중개사무소에 속하거나 사업자로 인증되면 매물을 올릴 수 있어요. */
export default async function BrokeragePage(): Promise<React.ReactElement> {
  const t = await getTranslations("organization.page");

  return (
    <main className="mx-auto flex max-w-xl flex-col gap-8 px-4 py-8">
      <header>
        <h1 className="text-2xl font-bold text-ink">{t("title")}</h1>
        <p className="mt-2 text-sm text-muted">{t("description")}</p>
      </header>
      <MyOrganizations />
    </main>
  );
}
