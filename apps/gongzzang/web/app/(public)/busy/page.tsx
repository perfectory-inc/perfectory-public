import { Button } from "@gongzzang/ui";
import { getTranslations } from "next-intl/server";
import { sanitizeReturnTo } from "@/lib/url";

/** What `proxy.ts` shows a person whose address asked too much in a minute. `to` is where the button tries again. */
export default async function BusyPage({
  searchParams,
}: {
  searchParams: Promise<{ to?: string }>;
}) {
  const t = await getTranslations("auth.busy");
  const { to } = await searchParams;
  return (
    <main className="mx-auto flex min-h-screen max-w-md flex-col items-center justify-center gap-6 p-8 text-center">
      <h1 className="text-display-md font-semibold text-ink">{t("title")}</h1>
      <p className="text-body-md text-muted">{t("description")}</p>
      <Button asChild size="lg" className="w-full">
        {/* A whole load, not a router move: the place may be a route handler (the sign-in's return). */}
        <a href={sanitizeReturnTo(to)}>{t("retry")}</a>
      </Button>
    </main>
  );
}
