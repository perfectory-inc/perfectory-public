import { getTranslations } from "next-intl/server";
import { BrokerageJoin } from "@/components/brokerages/brokerage-join";

/** `/invite/{code}` — 사무소 초대 링크. 로그인·가입·본인인증 뒤 그 사무소에 합류해요(대표가 받는 단계 없음). */
export default async function InvitePage({
  params,
}: {
  params: Promise<{ code: string }>;
}): Promise<React.ReactElement> {
  const { code } = await params;
  const t = await getTranslations("brokerage.join");

  return (
    <main className="mx-auto max-w-xl px-4 py-8">
      <h1 className="mb-6 text-2xl font-bold text-[var(--color-ink)]">{t("title")}</h1>
      <BrokerageJoin code={code} />
    </main>
  );
}
