import { Button } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { API } from "@/lib/routes";

/** The way out of a screen a signed-in person is held at until they answer it. Logging out opens the map. */
export function LogOut({
  note = false,
}: {
  /** Say what is left to a visitor: the screen cannot be answered now. */
  readonly note?: boolean;
}): React.ReactElement {
  const t = useTranslations("auth.profile");
  return (
    <form
      action={API.auth.logout}
      method="POST"
      className="mt-6 flex flex-wrap items-center gap-x-3 gap-y-2"
    >
      <Button type="submit" variant="secondary">
        {t("logoutButton")}
      </Button>
      {note && <span className="text-body-sm text-muted">{t("logoutNote")}</span>}
    </form>
  );
}
