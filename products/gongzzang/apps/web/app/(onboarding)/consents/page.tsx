import type { Route } from "next";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";
import { ConsentsForm } from "@/components/members/consents-form";
import { fetchServerMembership } from "@/lib/members/membership-server";
import { ROUTES } from "@/lib/routes";
import { requireSession } from "@/lib/session/require-session";

/** `/consents` — 중대한 변경의 새 판이 시행되면 회원이 다음 로그인 때 다시 답해요. 남은 판이 없으면 앱으로. */
export default async function ConsentsPage(): Promise<React.ReactElement> {
  const membership = await fetchServerMembership(await requireSession());
  if (!membership.member) {
    redirect(ROUTES.signUp as Route);
  }
  if (membership.terms.length === 0) {
    redirect(ROUTES.listings.index as Route);
  }
  const t = await getTranslations("membership.consents");
  return (
    <>
      <header className="mb-6">
        <h1 className="text-2xl font-bold text-[var(--color-ink)]">{t("title")}</h1>
        <p className="mt-2 text-sm text-[var(--color-muted)]">{t("description")}</p>
      </header>
      <ConsentsForm terms={membership.terms} />
    </>
  );
}
