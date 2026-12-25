import type { Route } from "next";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";
import { ConsentsForm } from "@/components/members/consents-form";
import { ConsentsManager } from "@/components/members/consents-manager";
import { LogOut } from "@/components/members/log-out";
import { firstToAnswer } from "@/lib/members/membership";
import { fetchServerMembership } from "@/lib/members/membership-server";
import { ROUTES } from "@/lib/routes";
import { requireSession } from "@/lib/session/require-session";

/**
 * `/consents` — 동의 관리. 가입의 필수 판이 중대하게 바뀌어 동의하지 않은 판이 남았으면 먼저 그 판을 묻고(로그인 때
 * 여기로 와요), 아니면 판마다 지금의 답을 보여 주고 선택 판을 켜고 끄게 해요.
 */
export default async function ConsentsPage(): Promise<React.ReactElement> {
  const membership = await fetchServerMembership(await requireSession());
  const next = firstToAnswer(membership);
  const asking = next === ROUTES.consents;
  if (next && !asking) redirect(next as Route);
  const t = await getTranslations(asking ? "membership.consents" : "membership.manage");
  return (
    <>
      <header className="mb-6">
        <h1 className="text-2xl font-bold text-ink">{t("title")}</h1>
        <p className="mt-2 text-sm text-muted">{t("description")}</p>
      </header>
      {asking ? <ConsentsForm terms={membership.terms} /> : <ConsentsManager />}
      {asking && <LogOut />}
    </>
  );
}
