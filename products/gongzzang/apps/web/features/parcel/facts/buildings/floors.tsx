"use client";
import { useTranslations } from "next-intl";
import type { FloorsResponse } from "@/lib/api/floors";

export function ParcelFloorsCard({ data }: { data: FloorsResponse }) {
  const t = useTranslations("panels.parcel.floors");
  const buildingText = useTranslations("parcel.buildings.list");
  if (data.buildings.length === 0) {
    return <div className="p-6 text-center text-muted">{t("none")}</div>;
  }
  return (
    <div className="flex flex-col gap-3 p-6">
      <header className="flex items-baseline gap-2">
        <h2 className="text-title-md font-semibold">{t("title")}</h2>
      </header>
      <ul className="flex flex-col gap-2">
        {data.buildings.map((b) => (
          <li key={b.id} className="rounded-md border border-hairline p-3 text-body-sm">
            <div className="font-semibold text-ink">{b.name.trim() || t("buildingFallback")}</div>
            <div className="text-muted">
              {b.above_ground == null
                ? buildingText("unknown")
                : t("aboveGround", { count: b.above_ground })}
              {b.below_ground > 0 && ` · ${t("belowGround", { count: b.below_ground })}`}
              {b.has_rooftop && ` · ${t("rooftop")}`}
            </div>
          </li>
        ))}
      </ul>
    </div>
  );
}
