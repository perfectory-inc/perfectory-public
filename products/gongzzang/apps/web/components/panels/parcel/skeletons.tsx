// apps/web/components/panels/parcel/skeletons.tsx
"use client";
import { Skeleton } from "@gongzzang/ui";
import { useTranslations } from "next-intl";
import { LoadFailed } from "@/components/load-failed";

export function ParcelLoadingSkeleton() {
  return (
    <div className="flex flex-col gap-3 p-6">
      <Skeleton className="h-6 w-32" />
      <Skeleton className="h-4 w-64" />
      <Skeleton className="h-4 w-48" />
      <Skeleton className="h-32 w-full" />
    </div>
  );
}

export function ParcelErrorCard({ error, retry }: { error: unknown; retry: () => void }) {
  const t = useTranslations("panels.parcel");
  return (
    <div className="p-6">
      <LoadFailed what={t("errors.loadFailed")} error={error} retry={retry} />
    </div>
  );
}

export function ParcelEmptyCard() {
  const t = useTranslations("panels.parcel");
  return <div className="p-6 text-center text-[var(--color-muted)]">{t("empty")}</div>;
}
