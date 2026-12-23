"use client";
import { Skeleton } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { LoadFailed } from "@/components/load-failed";

export function ListingLoadingSkeleton() {
  return (
    <div className="flex flex-col gap-3 p-6">
      <Skeleton className="aspect-[4/3] w-full" />
      <Skeleton className="h-6 w-32" />
      <Skeleton className="h-4 w-64" />
    </div>
  );
}

export function ListingErrorCard({ error, retry }: { error: unknown; retry: () => void }) {
  const t = useTranslations("panels.listing");
  return (
    <div className="p-6">
      <LoadFailed what={t("errors.loadFailed")} error={error} retry={retry} />
    </div>
  );
}

export function ListingEmptyCard() {
  const t = useTranslations("panels.listing");
  return <div className="p-6 text-center text-[var(--color-muted)]">{t("notFound")}</div>;
}
