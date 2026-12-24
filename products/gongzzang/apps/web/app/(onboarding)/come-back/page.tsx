import type { Route } from "next";
import { redirect } from "next/navigation";
import { getTranslations } from "next-intl/server";
import { IdentityGate } from "@/components/members/identity-gate";
import { IdentityRecordForm } from "@/components/members/identity-record-form";
import { LogOut } from "@/components/members/log-out";
import { firstToAnswer } from "@/lib/members/membership";
import { fetchServerMembership } from "@/lib/members/membership-server";
import { formatDay } from "@/lib/members/organizations";
import { ROUTES } from "@/lib/routes";
import { requireSession } from "@/lib/session/require-session";

/** `/come-back` — 탈퇴한 회원이 지난 정보를 지우기 전에 본인인증하고 돌아와요. 아니면 갈 곳으로 보내요. */
export default async function ComeBackPage(): Promise<React.ReactElement> {
  const membership = await fetchServerMembership(await requireSession());
  const next = firstToAnswer(membership);
  if (next !== ROUTES.comeBack) redirect((next ?? ROUTES.listings.index) as Route);
  const ready = membership.terms.identity_ready;
  const until = membership.may_return_until;
  const t = await getTranslations("membership.comeBack");
  return (
    <>
      <header className="mb-6">
        <h1 className="text-2xl font-bold text-ink">{t("title")}</h1>
        {until && <p className="mt-2 text-sm text-ink">{t("until", { day: formatDay(until) })}</p>}
        <p className="mt-2 text-sm text-muted">{t("description")}</p>
      </header>
      <IdentityGate ready={ready}>
        <IdentityRecordForm returning />
      </IdentityGate>
      <LogOut note={!ready} />
    </>
  );
}
