"use client";

import { useTranslations } from "next-intl";
import type { ReactNode } from "react";
import type { ParcelDocument } from "@/lib/api/parcels";
import { formatArea, formatPriceKrw, UNITS } from "@/lib/listings/format";
import { Group, type ParcelFact, Rows, UNSAID, useSource } from "../../fact";
import text from "./ko.json";
import { fetchOwnership, latestChange, type Ownership, ownerKinds } from "./ownership";

export const land: ParcelFact<Ownership | null> = {
  id: "land",
  text,
  query: (pnu) => ({
    queryKey: ["panel", "parcel", "ownership", pnu],
    queryFn: ({ signal }) => fetchOwnership(pnu, signal),
    // The lane changes when the 토지소유 file does, twice a year.
    staleTime: 60 * 60_000,
  }),
  sections(answer, { data }) {
    const content = <LandSection data={data} ownership={answer ?? null} />;
    return [{ id: "land", label: text.section, content }];
  },
};

/** 토지특성's six fields in the source's order, "-" where it says nothing. */
function characteristicRows(
  t: ReturnType<typeof useTranslations<"parcel.land">>,
  data: ParcelDocument,
): [string, ReactNode][] {
  const c = data.characteristics;
  const area = c?.area_m2;
  return [
    [t("category"), c?.land_category ?? UNSAID],
    [t("area"), area != null ? formatArea(area) : UNSAID],
    [t("useSituation"), c?.land_use_situation ?? UNSAID],
    [t("terrainHeight"), c?.terrain_height ?? UNSAID],
    [t("terrainShape"), c?.terrain_shape ?? UNSAID],
    [t("roadContact"), c?.road_contact ?? UNSAID],
  ];
}

/**
 * 소유 from the 토지소유 lane: the parcel's own owners counted by 소유구분, how many
 * co-owners, the newest change, where the owners live relative to the land, and for a collective
 * building on it how many unit owners of each 소유구분. Every value is the provider's word; a field
 * the source leaves out is "-" or not shown.
 */
function OwnershipGroup({ ownership }: { ownership: Ownership }) {
  const t = useTranslations("parcel.land");
  const kinds = ownerKinds(ownership)
    .map(([kind, count]) => (count > 1 ? `${kind ?? UNSAID} ${count}` : (kind ?? UNSAID)))
    .join(" · ");
  const latest = latestChange(ownership);
  const residences = [
    ...new Set(ownership.owners.map((o) => o.residence_kind_name).filter((r): r is string => !!r)),
  ];
  const units = ownership.unit_owner_kinds
    .map((k) => `${k.ownership_kind_name ?? UNSAID} ${k.count.toLocaleString("ko-KR")}`)
    .join(" · ");
  const rows: [string, ReactNode][] = [];
  if (ownership.owners.length > 0) {
    rows.push([t("ownerKinds"), kinds]);
    rows.push([t("ownerCount"), t("coOwnerCount", { count: ownership.ownerTotal })]);
    rows.push([
      t("latestChange"),
      latest
        ? `${latest.ownership_changed_on} ${latest.ownership_change_reason ?? ""}`.trim()
        : UNSAID,
    ]);
    rows.push([t("residence"), residences.length > 0 ? residences.join(" · ") : UNSAID]);
  }
  if (ownership.unit_owner_total > 0) {
    rows.push([
      t("unitOwners"),
      `${units} (${t("unitOwnerCount", { count: ownership.unit_owner_total.toLocaleString("ko-KR") })})`,
    ]);
  }
  if (rows.length === 0) return null;
  return (
    <Group
      title={t("name")}
      note={
        ownership.base_year_month
          ? t("ownershipLaneSource", { month: ownership.base_year_month })
          : t("ownershipLaneSourceUndated")
      }
    >
      <Rows rows={rows} />
    </Group>
  );
}

function LandSection({ data, ownership }: { data: ParcelDocument; ownership: Ownership | null }) {
  const t = useTranslations("parcel.land");
  const source = useSource(data.through);
  const area = data.characteristics?.area_m2;
  const price = data.price;
  const moves = [...(data.transfer_history ?? [])].sort((a, b) =>
    (b.moved_at ?? "").localeCompare(a.moved_at ?? ""),
  );
  return (
    <div>
      <Group
        title={t("characteristics")}
        note={source(t("characteristicsSource"), "land_characteristic")}
      >
        <Rows rows={characteristicRows(t, data)} />
      </Group>
      <Group
        title={t("price")}
        note={
          price
            ? t("priceBase", {
                year: price.base_year,
                month: price.base_month,
                announced: price.announced_date ?? UNSAID,
              })
            : undefined
        }
      >
        {price ? (
          <Rows
            rows={[
              [t("pricePerM2"), `${price.price_per_m2.toLocaleString("ko-KR")}${UNITS.krw}`],
              ...(area != null
                ? ([[t("priceTotal"), formatPriceKrw(price.price_per_m2 * area)]] as [
                    string,
                    ReactNode,
                  ][])
                : []),
            ]}
          />
        ) : (
          <p className="text-body-sm text-muted">{t("noPrice")}</p>
        )}
      </Group>
      {ownership ? (
        <OwnershipGroup ownership={ownership} />
      ) : (
        data.forest_ledger && (
          <Group title={t("name")} note={source(t("ownershipSource"), "land_forest_ledger")}>
            <Rows
              rows={[
                [t("ownershipKind"), data.forest_ledger.ownership_kind_name ?? UNSAID],
                [
                  t("coOwners"),
                  data.forest_ledger.co_owner_count != null
                    ? t("coOwnerCount", { count: data.forest_ledger.co_owner_count })
                    : UNSAID,
                ],
              ]}
            />
          </Group>
        )
      )}
      <Group title={t("moves")} note={source(t("movesSource"), "land_transfer_history")}>
        {moves.length > 0 ? (
          <ol className="flex flex-col gap-1.5 text-body-sm">
            {moves.map((move, i) => (
              <li
                // biome-ignore lint/suspicious/noArrayIndexKey: two moves may share a date and a reason; their order is the identity.
                key={i}
                className="grid grid-cols-[6.5em_1fr] gap-3"
              >
                <time className="text-muted tabular-nums">{move.moved_at ?? UNSAID}</time>
                <span className="text-ink">{move.reason ?? UNSAID}</span>
              </li>
            ))}
          </ol>
        ) : (
          <p className="text-body-sm text-muted">{t("noMoves")}</p>
        )}
      </Group>
    </div>
  );
}
