import { useTranslations } from "next-intl";

/** What asks for 본인인증, or while the service cannot start one, that alone: nobody fills in what cannot be sent. */
export function IdentityGate({
  ready,
  children,
}: {
  readonly ready: boolean;
  readonly children: React.ReactNode;
}): React.ReactNode {
  const t = useTranslations("identity");
  if (ready) return children;
  return (
    <p role="status" className="rounded-md bg-surface-card px-4 py-3 text-body-sm text-ink">
      {t("notReady")}
    </p>
  );
}
