import { useTranslations } from "next-intl";
import { Inquiry } from "@/components/members/inquiry";
import type { Suspension } from "@/lib/members/membership";
import { formatDay } from "@/lib/members/organizations";

/** 이용이 정지된 회원에게 화면마다: 까닭, 끝나는 날, 문의. */
export function SuspendedNotice({
  suspension,
}: {
  readonly suspension: Suspension | null;
}): React.ReactElement {
  const t = useTranslations("membership.suspended");
  const rule = `rule.${suspension?.rule}`;
  return (
    <section
      aria-label={t("title")}
      className="flex shrink-0 flex-col gap-1 border-b border-hairline bg-surface-card px-4 py-3 text-body-sm text-ink"
    >
      <p className="font-medium">{t("title")}</p>
      {t.has(rule) && <p>{t(rule)}</p>}
      <p>{suspension?.until ? t("until", { day: formatDay(suspension.until) }) : t("noEnd")}</p>
      <p className="text-muted">{t("still")}</p>
      <Inquiry />
    </section>
  );
}
